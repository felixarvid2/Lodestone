//! Secure device capabilities and activated input pickers. No direct I/O.
pub(super) mod selection;
use super::{
    forms::control,
    illegal,
    permissions::{Decision, Request, activate, request},
    web,
};
use boa_engine::{
    Context, JsResult, JsString, JsValue,
    object::builtins::{JsArray, JsUint8Array},
};
use lode_dom::{Document, NodeId, forms};

fn kind(d: &Document, n: NodeId) -> Option<String> {
    let e = d.element(n)?;
    if e.name != "input" || !d.is_html_element(n) || forms::is_disabled(d, n) || d.inert(n) {
        return None;
    }
    let k = e.attr("type")?.to_ascii_lowercase();
    matches!(k.as_str(), "file" | "color" | "date" | "time").then_some(k)
}
impl crate::JsContext {
    pub(crate) fn sweep_selections(&self) {
        selection::sweep(&self.ctx);
    }

    pub(crate) fn picker_target(&self, n: NodeId) -> bool {
        self.dom
            .as_ref()
            .and_then(|s| s.doc().ok())
            .is_some_and(|d| {
                d.is_inclusive_ancestor(d.root(), n) && kind(&d, n).as_deref() == Some("file")
            })
    }
}
fn pick(el: &JsValue, ctx: &mut Context) -> JsResult<JsValue> {
    let (n, s) = control(el, "input")?;
    let (kind, accept, multiple, directory) = {
        let d = s.doc()?;
        let k = kind(&d, n).ok_or_else(|| s.exc("InvalidStateError", "Picker unavailable"))?;
        let e = d.element(n).ok_or_else(illegal)?;
        let accept = e.attr("accept").unwrap_or("");
        if accept.len() > 4096 {
            return Err(s.exc("QuotaExceededError", "Accept list too long"));
        }
        (
            k,
            accept.to_owned(),
            e.attr("multiple").is_some(),
            e.attr("webkitdirectory").is_some(),
        )
    };
    if !activate(ctx) {
        return Err(s.exc("NotAllowedError", "User activation required"));
    }
    match request(
        ctx,
        Request::Picker {
            kind: kind.clone(),
            accept,
            multiple,
            directory,
        },
    ) {
        Decision::Files(files) if kind == "file" => file_list(&s, files, multiple, ctx),
        Decision::Text(v) if kind != "file" && v.len() <= 128 => Ok(JsString::from(v).into()),
        Decision::Cancel => Ok(JsValue::null()),
        _ => Err(s.exc("NotSupportedError", "No host picker")),
    }
}

pub(super) fn device(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let st = |i: usize| {
        a.get(i)
            .and_then(JsValue::as_string)
            .map(|v| v.to_std_string_lossy())
            .unwrap_or_default()
    };
    let n = |i: usize| a.get(i).and_then(JsValue::as_number).unwrap_or_default() as u32;
    let op = st(0);
    if op == "input" {
        let (id, s) = control(a.get(1).ok_or_else(illegal)?, "input")?;
        let doc = s.doc()?;
        return Ok(
            (doc.element(id).and_then(forms::input_type) == Some(forms::InputType::File)).into(),
        );
    }
    if op == "selected" {
        return selection::access(a, ctx);
    }
    if op == "picker" {
        return pick(&a[1], ctx);
    }
    if !web::secure(ctx) {
        return Ok(false.into());
    }
    let ask = |r| request(ctx, r);
    let status = |d| {
        JsValue::from(JsString::from(match d {
            Decision::Grant => "granted",
            Decision::Prompt => "default",
            _ => "denied",
        }))
    };
    let granted = match op.as_str() {
        "permission" => return Ok(status(ask(Request::Query("notifications".into())))),
        "notify" => {
            return Ok(status(if activate(ctx) {
                ask(Request::RequestNotifications)
            } else {
                Decision::Deny
            }));
        }
        "show" => {
            let (id, title, body, tag) = (n(1), st(2), st(3), st(4));
            title.len() + body.len() + tag.len() <= 8192
                && ask(Request::ShowNotification {
                    id,
                    title,
                    body,
                    tag,
                }) == Decision::Grant
        }
        "close" => ask(Request::CloseNotification(n(1))) == Decision::Grant,
        "share" | "canShare" => {
            let (title, text, url) = (st(1), st(2), st(3));
            if title.len() + text.len() + url.len() > 65536
                || (!url.is_empty()
                    && !url::Url::parse(&url).is_ok_and(|u| {
                        matches!(u.scheme(), "http" | "https")
                            && u.username().is_empty()
                            && u.password().is_none()
                    }))
            {
                return Ok(false.into());
            }
            if op == "share" {
                activate(ctx) && ask(Request::Share { title, text, url }) == Decision::Grant
            } else {
                ask(Request::CanShare { title, text, url }) == Decision::Grant
            }
        }
        "vibrate" => {
            let pattern = (1..a.len().min(100)).map(|i| n(i).min(10000)).collect();
            activate(ctx) && ask(Request::Vibrate(pattern)) == Decision::Grant
        }
        "geo" => {
            let timeout_ms = n(2);
            let d = ask(Request::Position {
                high_accuracy: a[1].to_boolean(),
                timeout_ms,
                maximum_age_ms: n(3),
            });
            return Ok(match d {
                Decision::Location {
                    latitude_e7,
                    longitude_e7,
                    accuracy_mm,
                } if latitude_e7.unsigned_abs() <= 900000000
                    && longitude_e7.unsigned_abs() <= 1800000000 =>
                {
                    JsArray::from_iter(
                        [
                            f64::from(latitude_e7) / 1e7,
                            f64::from(longitude_e7) / 1e7,
                            f64::from(accuracy_mm) / 1000.,
                        ]
                        .map(JsValue::from),
                        ctx,
                    )
                    .into()
                }
                Decision::Timeout => 3.into(),
                Decision::Unavailable => 2.into(),
                _ => 1.into(),
            });
        }
        _ => false,
    };
    Ok(granted.into())
}

/// Most bytes of the files of one selection or drop, together.
const MAX_SELECTED_BYTES: usize = 16 * 1024 * 1024;

pub(super) fn file_list(
    s: &super::Shared,
    files: Vec<super::permissions::PickedFile>,
    multiple: bool,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    if files.len() > 32
        || (!multiple && files.len() > 1)
        || files.iter().any(|f| {
            f.name.len() > 255 || f.content_type.len() > 255 || f.name.contains(['/', '\\', '\0'])
        })
        || files
            .iter()
            .fold(0usize, |size, f| size.saturating_add(f.bytes.len()))
            > MAX_SELECTED_BYTES
    {
        return Err(s.exc("QuotaExceededError", "Selected file limit"));
    }
    if files.is_empty() {
        return Ok(JsValue::null());
    }
    let mut list = Vec::<JsValue>::new();
    for f in files {
        list.push(JsString::from(f.name).into());
        list.push(JsString::from(f.content_type).into());
        list.push((f.last_modified as f64).into());
        list.push(JsUint8Array::from_iter(f.bytes, ctx)?.into());
    }
    Ok(JsArray::from_iter(list, ctx).into())
}

pub(super) static PICKER: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("picker.js"),
    hooks: &[device, web::blob_bytes],
};
pub(super) static SECURE: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("devices.js"),
    hooks: &[device, super::lazy::later],
};

/// Keep only the two private installers in the input driver. A picker
/// click need not install the secure APIs and cannot grant them access.
pub(super) fn driver(ctx: &mut Context, lazy: &super::lazy::Lazy) -> JsResult<JsValue> {
    use super::lazy::{self, ENUMERABLE, HIDDEN, METHOD};
    use boa_engine::js_string;
    let global = ctx.global_object();
    let ops = lazy::capture(
        ctx,
        r#"(function(){
        const bind=f=>Function.call.bind(f),desc=Object.getOwnPropertyDescriptor;
        const input=HTMLInputElement.prototype,value=desc(input,"value");
        return Object.freeze({__proto__:null,input,read:bind(value.get),write:bind(value.set),
            name:bind(desc(File.prototype,"name").get),toggle:bind(Element.prototype.toggleAttribute)});
    })()"#,
    )?;
    let input = ops
        .as_object()
        .ok_or_else(illegal)?
        .get(js_string!("input"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let pick = lazy.defer_with(
        ctx,
        &PICKER,
        &[
            (&global, "FileList", HIDDEN),
            (&input, "files", ENUMERABLE),
            (&input, "value", ENUMERABLE),
            (&input, "accept", ENUMERABLE),
            (&input, "multiple", ENUMERABLE),
            (&input, "webkitdirectory", ENUMERABLE),
            (&input, "showPicker", METHOD),
        ],
        Some(ops),
    )?;
    let secure = if web::secure(ctx) {
        let nav = global
            .get(js_string!("navigator"), ctx)?
            .as_object()
            .ok_or_else(illegal)?;
        let host = lazy::capture(
            ctx,
            r#"(function(){
            const getter=(p,k)=>Function.call.bind(Object.getOwnPropertyDescriptor(p,k).get);
            return Object.freeze({__proto__:null,nav:navigator,URL,
                href:getter(URL.prototype,"href"),base:getter(Document.prototype,"URL"),
                size:getter(Map.prototype,"size"),min:Math.min,max:Math.max,now:Date.now,
                delay:globalThis.setTimeout,clear:globalThis.clearTimeout});
        })()"#,
        )?;
        lazy.defer_with(
            ctx,
            &SECURE,
            &[
                (&global, "Notification", HIDDEN),
                (&nav, "geolocation", HIDDEN),
                (&nav, "canShare", METHOD),
                (&nav, "share", METHOD),
                (&nav, "vibrate", METHOD),
            ],
            Some(host),
        )?
        .into()
    } else {
        JsValue::undefined()
    };
    lazy::capture(
        ctx,
        r#"(function(picker,secure){
        return function(cmd,el,id,type){
            if(cmd==="picker")return picker().defaultPick(el);
            if(cmd==="fileList")return picker().fileList(el);
            if(secure)return secure()(id,type);
        }
    })"#,
    )?
    .as_callable()
    .ok_or_else(illegal)?
    .call(&JsValue::undefined(), &[pick.into(), secure], ctx)
}
