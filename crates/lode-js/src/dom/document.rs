//! HTML document members. Lifecycle transitions come from the parser and
//! resource loader; a standalone or inert, already parsed document is complete.
use super::{
    Builder, MAX_DOC_NODES, MAX_TEXT_BYTES, accessor, arg_string, arg_string_required,
    collections::{self, Source},
    getter, method, navigation, node, read, this_document, tree, wrap_opt,
};
use boa_engine::property::Attribute;
use boa_engine::{Context, JsResult, JsString, JsValue, NativeFunction};
use lode_dom::Document;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyState {
    Loading,
    Interactive,
    Complete,
}

impl crate::JsCtx<'_> {
    /// Set the host's document readiness. Returns true only for a transition.
    pub fn set_document_ready_state(&mut self, state: ReadyState) -> bool {
        self.dom
            .as_ref()
            .is_some_and(|s| s.ready.replace(state) != state)
    }
    /// Only the referrer actually chosen by the loader for the final request.
    pub fn set_document_referrer(&mut self, url: Option<&url::Url>) {
        if let Some(s) = &self.dom {
            *s.referrer.borrow_mut() = url.map_or_else(String::new, |u| u.as_str().to_owned());
        }
    }
    /// The canonical name of the encoding used by the document loader.
    pub fn set_document_charset(&mut self, charset: &'static str) {
        if let Some(s) = &self.dom {
            s.charset.set(charset)
        }
    }
}

fn title(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_document(this)?;
    Ok(JsString::from(
        read(&s, id, |d| {
            if let Some(svg) = svg_root(d, id) {
                return d
                    .children(svg)
                    .find(|&n| d.is_element(n, "title") && d.namespace(n) == d.namespace(svg))
                    .map(|n| d.text_content(n));
            }
            d.title()
        })?
        .unwrap_or_default(),
    )
    .into())
}

fn svg_root(d: &Document, id: lode_dom::NodeId) -> Option<lode_dom::NodeId> {
    d.children(id)
        .find(|&n| d.element(n).is_some())
        .filter(|&n| {
            d.is_element(n, "svg")
                && d.element(n).is_some_and(|e| {
                    e.namespace == lode_dom::Namespace::Svg
                        || e.attr("xmlns") == Some("http://www.w3.org/2000/svg")
                })
        })
}
fn set_title(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (root, s) = this_document(this)?;
    let value = arg_string(args, 0, ctx)?;
    if value.len() > MAX_TEXT_BYTES {
        return Err(s.exc("QuotaExceededError", "the title is too long"));
    }
    let id = {
        let mut d = s.doc_mut()?;
        let svg = svg_root(&d, root);
        let existing = if let Some(svg) = svg {
            d.children(svg)
                .find(|&n| d.is_element(n, "title") && d.namespace(n) == d.namespace(svg))
        } else {
            collections::ElementsBelow::new(&d, root)
                .find(|&n| d.is_html_element(n) && d.is_element(n, "title"))
        };
        if let Some(id) = existing {
            id
        } else {
            let Some(head) = svg.or_else(|| d.head()) else {
                return Ok(JsValue::undefined());
            };
            if d.live_count() + 1 + usize::from(!value.is_empty()) > MAX_DOC_NODES {
                return Err(s.exc("QuotaExceededError", "too many nodes"));
            }
            let ns = d.namespace(head);
            let id = d.create_element_in("title", ns, vec![]);
            let before = svg.and_then(|n| d.node(n).first_child());
            d.insert_before(head, id, before)
                .map_err(|e| tree::dom_error(&s, e))?;
            id
        }
    };
    let title = super::wrap_inside(&s, id, ctx)?;
    tree::set_text_content(&title, &[JsString::from(value).into()], ctx)
}

fn list(this: &JsValue, ctx: &mut Context, tag: &str) -> JsResult<JsValue> {
    let (root, s) = this_document(this)?;
    collections::new_by_tag_name(ctx, &s, root, tag)
}

/// `document.bgColor` and the like (HTML §16.3): the attribute of the body, `""` without one.
fn body_color(b: &mut Builder<'_>, name: &'static str, attribute: &'static str) {
    let realm = b.context().realm().clone();
    let get = NativeFunction::from_copy_closure(move |this, _, _| {
        let (_, s) = this_document(this)?;
        let d = s.doc()?;
        let body = super::node::document_body(&d).filter(|&n| d.is_element(n, "body"));
        let value = body.and_then(|n| d.element(n)?.attr(attribute));
        Ok(JsString::from(value.unwrap_or("")).into())
    })
    .to_js_function(&realm);
    let set = NativeFunction::from_copy_closure(move |this, args, ctx| {
        this_document(this)?;
        let value = match args.first() {
            Some(v) if v.is_null() => String::new(),
            _ => arg_string(args, 0, ctx)?,
        };
        let (_, s) = this_document(this)?;
        let body = {
            let d = s.doc()?;
            super::node::document_body(&d).filter(|&n| d.is_element(n, "body"))
        };
        if let Some(body) = body {
            super::node::set_named_attribute(&s, body, attribute, &value)?;
            super::observer::after_mutation(ctx)?;
        }
        Ok(JsValue::undefined())
    })
    .to_js_function(&realm);
    let shown = Attribute::CONFIGURABLE | Attribute::ENUMERABLE;
    b.accessor(JsString::from(name), Some(get), Some(set), shown);
}

pub(super) fn members(b: &mut Builder<'_>) {
    accessor(b, "title", title, set_title);
    for (name, attribute) in [
        ("fgColor", "text"),
        ("bgColor", "bgcolor"),
        ("linkColor", "link"),
        ("vlinkColor", "vlink"),
        ("alinkColor", "alink"),
    ] {
        body_color(b, name, attribute);
    }
    // No element has this name: the list is empty, as HTML says.
    getter(b, "applets", |t, _, c| list(t, c, " "));
    getter(b, "forms", |t, _, c| list(t, c, "form"));
    getter(b, "images", |t, _, c| list(t, c, "img"));
    getter(b, "embeds", |t, _, c| list(t, c, "embed"));
    getter(b, "anchors", |t, _, ctx| {
        let (root, s) = this_document(t)?;
        collections::live_list(
            ctx,
            &s,
            root,
            Source::Html {
                kind: collections::HtmlList::Anchors,
            },
            true,
        )
    });
    getter(b, "scripts", |t, _, c| list(t, c, "script"));
    getter(b, "links", |t, _, ctx| {
        let (root, s) = this_document(t)?;
        collections::live_list(ctx, &s, root, Source::Links, true)
    });
    method(b, "getElementsByName", 1, |t, args, ctx| {
        let (root, s) = this_document(t)?;
        let name = arg_string_required(args, 0, ctx, "getElementsByName")?;
        collections::live_list(ctx, &s, root, Source::Named { name }, false)
    });
    getter(b, "readyState", |t, _, _| {
        let (_, s) = this_document(t)?;
        Ok(JsString::from(match s.ready.get() {
            ReadyState::Loading => "loading",
            ReadyState::Interactive => "interactive",
            ReadyState::Complete => "complete",
        })
        .into())
    });
    getter(b, "URL", |t, _, _| {
        let (_, s) = this_document(t)?;
        Ok(JsString::from(
            navigation::shown_url(&s)
                .as_ref()
                .map_or("about:blank", |u| u.as_str()),
        )
        .into())
    });
    getter(b, "referrer", |this, _, _| {
        let (_, s) = this_document(this)?;
        Ok(JsString::from(s.referrer.borrow().as_str()).into())
    });
    accessor(
        b,
        "domain",
        |this, _, _| {
            let (_, s) = this_document(this)?;
            let url = navigation::document_url(&s);
            Ok(JsString::from(url.as_ref().and_then(url::Url::host_str).unwrap_or("")).into())
        },
        |this, _, _| {
            let (_, s) = this_document(this)?;
            Err(s.exc("SecurityError", "Changing the origin is not supported"))
        },
    );
    getter(b, "characterSet", |t, _, _| {
        Ok(JsString::from(this_document(t)?.1.charset.get()).into())
    });
    getter(b, "compatMode", |t, _, _| {
        let (id, s) = this_document(t)?;
        Ok(JsString::from(if read(&s, id, Document::quirks_mode)? {
            "BackCompat"
        } else {
            "CSS1Compat"
        })
        .into())
    });
    getter(b, "activeElement", |t, _, _| {
        let (id, s) = this_document(t)?;
        if !s.scripting() {
            return Ok(JsValue::null());
        }
        let active = read(&s, id, |d| {
            d.focus()
                .filter(|&n| d.is_inclusive_ancestor(id, n))
                .map(|n| d.retarget(n, Some(id)))
                .or_else(|| node::document_body(d))
                .or_else(|| d.document_element())
        })?;
        wrap_opt(&s, active)
    });
    method(b, "hasFocus", 0, |t, _, ctx| {
        let (id, s) = this_document(t)?;
        read(&s, id, |d| {
            (s.scripting()
                && !ctx
                    .get_data::<super::platform::ViewInfo>()
                    .is_some_and(|v| v.hidden)
                && d.focus().is_some_and(|n| d.is_inclusive_ancestor(id, n)))
            .into()
        })
    });
    getter(b, "visibilityState", |t, _, ctx| {
        Ok(JsString::from(
            if this_document(t)?.1.scripting()
                && !ctx
                    .get_data::<super::platform::ViewInfo>()
                    .is_some_and(|v| v.hidden)
            {
                "visible"
            } else {
                "hidden"
            },
        )
        .into())
    });
    getter(b, "hidden", |t, _, ctx| {
        Ok((!this_document(t)?.1.scripting()
            || ctx
                .get_data::<super::platform::ViewInfo>()
                .is_some_and(|v| v.hidden))
        .into())
    });
}
