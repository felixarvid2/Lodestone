//! `DOMException` (WebIDL §3.14.1, "Exceptions", and the DOM Standard's legacy code table).
//!
//! Every DOM error a binding throws is a `DOMException`: an object that inherits from
//! `Error.prototype` (so `e instanceof Error` and `String(e)` work), carries `name`, `message`
//! and the legacy numeric `code`, and is created with [`exception`]. Script can construct one
//! (`new DOMException(message, name)`). TypeErrors for wrong receivers and arguments stay plain
//! `TypeError`s, as in browsers.
//!
//! The error names this crate throws today: `HierarchyRequestError`, `NotFoundError`,
//! `WrongDocumentError`, `InvalidCharacterError`, `InvalidStateError` (a stale wrapper, a document
//! borrowed by the host), `SyntaxError` (a bad selector), `QuotaExceededError` (a cap of
//! [`crate::dom`] was hit).

use boa_engine::object::ConstructorBuilder;
use boa_engine::property::Attribute;
use boa_engine::{
    Context, JsData, JsError, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction,
};
use boa_gc::{Finalize, Trace};

/// `(name, legacy code, constant name)`, the DOM Standard's table. `code` is 0 for every other
/// name.
const TABLE: &[(&str, u16, &str)] = &[
    ("IndexSizeError", 1, "INDEX_SIZE_ERR"),
    ("HierarchyRequestError", 3, "HIERARCHY_REQUEST_ERR"),
    ("WrongDocumentError", 4, "WRONG_DOCUMENT_ERR"),
    ("InvalidCharacterError", 5, "INVALID_CHARACTER_ERR"),
    (
        "NoModificationAllowedError",
        7,
        "NO_MODIFICATION_ALLOWED_ERR",
    ),
    ("NotFoundError", 8, "NOT_FOUND_ERR"),
    ("NotSupportedError", 9, "NOT_SUPPORTED_ERR"),
    ("InUseAttributeError", 10, "INUSE_ATTRIBUTE_ERR"),
    ("InvalidStateError", 11, "INVALID_STATE_ERR"),
    ("SyntaxError", 12, "SYNTAX_ERR"),
    ("InvalidModificationError", 13, "INVALID_MODIFICATION_ERR"),
    ("NamespaceError", 14, "NAMESPACE_ERR"),
    ("InvalidAccessError", 15, "INVALID_ACCESS_ERR"),
    ("TypeMismatchError", 17, "TYPE_MISMATCH_ERR"),
    ("SecurityError", 18, "SECURITY_ERR"),
    ("NetworkError", 19, "NETWORK_ERR"),
    ("AbortError", 20, "ABORT_ERR"),
    ("URLMismatchError", 21, "URL_MISMATCH_ERR"),
    ("QuotaExceededError", 22, "QUOTA_EXCEEDED_ERR"),
    ("TimeoutError", 23, "TIMEOUT_ERR"),
    ("InvalidNodeTypeError", 24, "INVALID_NODE_TYPE_ERR"),
    ("DataCloneError", 25, "DATA_CLONE_ERR"),
];

/// The legacy code of `name`, 0 when it has none.
fn code_of(name: &str) -> u16 {
    TABLE
        .iter()
        .find(|(n, _, _)| *n == name)
        .map_or(0, |(_, c, _)| *c)
}

/// The native data of a `DOMException` object.
#[derive(Trace, JsData)]
pub(super) struct DomExceptionData {
    #[unsafe_ignore_trace]
    name: JsString,
    #[unsafe_ignore_trace]
    message: JsString,
    #[unsafe_ignore_trace]
    code: u16,
}

impl Finalize for DomExceptionData {}

/// A new `DOMException` with prototype `proto` as a throwable error.
pub(super) fn exception(proto: &JsObject, name: &str, message: impl Into<String>) -> JsError {
    let data = DomExceptionData {
        name: JsString::from(name),
        message: JsString::from(message.into()),
        code: code_of(name),
    };
    JsError::from_opaque(JsObject::from_proto_and_data(proto.clone(), data).into())
}

/// `"Name: message"` when `e` is a thrown `DOMException`; how [`crate::JsError::Thrown`] reads
/// it.
pub(crate) fn describe(e: &JsError) -> Option<String> {
    let obj = e.as_opaque()?.as_object()?;
    let d = obj.downcast_ref::<DomExceptionData>()?;
    Some(format!(
        "{}: {}",
        d.name.to_std_string_escaped(),
        d.message.to_std_string_escaped()
    ))
}

fn this_exception<R>(this: &JsValue, f: impl FnOnce(&DomExceptionData) -> R) -> JsResult<R> {
    let obj = this.as_object().ok_or_else(illegal)?;
    let d = obj.downcast_ref::<DomExceptionData>().ok_or_else(illegal)?;
    Ok(f(&d))
}

fn illegal() -> JsError {
    JsNativeError::typ()
        .with_message("Illegal invocation")
        .into()
}

/// `new DOMException(message = "", name = "Error")`. `this` is the new target.
fn construct(new_target: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(target) = new_target.as_object() else {
        return Err(JsNativeError::typ()
            .with_message("Failed to construct 'DOMException': Please use the 'new' operator")
            .into());
    };
    let proto = target
        .get(boa_engine::js_string!("prototype"), ctx)?
        .as_object()
        .ok_or_else(|| JsNativeError::typ().with_message("DOMException: bad prototype"))?;
    let message = match args.first() {
        Some(v) if !v.is_undefined() => v.to_string(ctx)?,
        _ => JsString::default(),
    };
    let name = match args.get(1) {
        Some(v) if !v.is_undefined() => v.to_string(ctx)?,
        _ => JsString::from("Error"),
    };
    let code = code_of(&name.to_std_string_lossy());
    Ok(JsObject::from_proto_and_data(
        proto,
        DomExceptionData {
            name,
            message,
            code,
        },
    )
    .into())
}

/// Builds the `DOMException` interface, registers the global and returns its prototype.
pub(super) fn install(ctx: &mut Context) -> JsResult<JsObject> {
    let error = ctx.intrinsics().constructors().error().clone();
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(construct));
    b.name("DOMException")
        .length(0)
        .inherit(error.prototype())
        .custom_prototype(error.constructor());
    for (name, f) in [
        (
            "name",
            (|this, _, _| this_exception(this, |d| d.name.clone().into())) as super::Native,
        ),
        ("message", |this, _, _| {
            this_exception(this, |d| d.message.clone().into())
        }),
        ("code", |this, _, _| {
            this_exception(this, |d| JsValue::from(i32::from(d.code)))
        }),
    ] {
        super::getter(&mut b, name, f);
    }
    // These legacy constants have no corresponding exception name.
    let retired = [
        (2, "DOMSTRING_SIZE_ERR"),
        (6, "NO_DATA_ALLOWED_ERR"),
        (16, "VALIDATION_ERR"),
    ];
    for (code, constant) in TABLE.iter().map(|&(_, c, k)| (c, k)).chain(retired) {
        let v = JsValue::from(i32::from(code));
        let attr = Attribute::ENUMERABLE; // read-only, permanent
        b.static_property(JsString::from(constant), v.clone(), attr);
        b.property(JsString::from(constant), v, attr);
    }
    let c = b.build();
    let ctor: JsObject = c.constructor();
    ctx.register_global_property(
        boa_engine::js_string!("DOMException"),
        ctor,
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )?;
    Ok(c.prototype())
}
