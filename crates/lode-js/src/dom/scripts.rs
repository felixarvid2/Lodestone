//! Only explicit createElement calls in the active document and
//! Range.createContextualFragment produce fresh scripts or module preload links. Other parsed fragments and inert documents never enter this registry.
//! The host takes newly connected elements at the end of a script turn.

use std::{collections::HashSet, rc::Rc};

use boa_engine::{JsResult, JsString, JsValue};
use lode_dom::{Document, NodeData, NodeId};

use super::{
    Builder, Shared, accessor, arg_string, illegal, navigation, node, read, this_element, tree,
    trusted,
};

const MAX_CREATED: usize = 1000;

#[derive(Default)]
pub(super) struct Created {
    // Force-async until the author sets the async IDL attribute.
    fresh: HashSet<NodeId>,
    pub(super) forced: HashSet<NodeId>,
    pub(super) current: Option<NodeId>,
    queued: Vec<(NodeId, bool)>,
    count: usize,
    links: usize,
}

impl Created {
    pub(super) fn created(&mut self, id: NodeId, link: bool) {
        if link {
            if self.links < MAX_CREATED {
                self.fresh.insert(id);
                self.links += 1;
            }
        } else if self.count < MAX_CREATED {
            self.fresh.insert(id);
            self.forced.insert(id);
            self.count += 1;
        }
    }

    /// An element of a contextual fragment: runs when inserted, and is async only if it says so.
    pub(super) fn parsed(&mut self, id: NodeId, link: bool) {
        self.created(id, link);
        self.forced.remove(&id);
    }

    pub(super) fn consider(&mut self, doc: &Document, id: NodeId) {
        if !self.fresh.contains(&id)
            || !doc.ancestors(id).any(|p| p == doc.root())
            || doc.in_template_contents(id)
        {
            return;
        }
        let Some(el) = doc.element(id) else { return };
        if doc.is_element(id, "link") {
            if !el.attr("href").is_some_and(|s| !s.trim().is_empty())
                || !el.attr("rel").is_some_and(|s| {
                    s.split_ascii_whitespace()
                        .any(|t| t.eq_ignore_ascii_case("modulepreload"))
                })
            {
                return;
            }
        } else if el.attr("src").is_none()
            && !doc
                .children(id)
                .any(|n| matches!(doc.data(n), NodeData::Text(t) if !t.is_empty()))
        {
            return;
        }
        if self.fresh.remove(&id) {
            self.queued.push((id, self.forced.contains(&id)));
        }
    }

    pub(super) fn inserted(&mut self, doc: &Document, parent: NodeId, node: NodeId) {
        if self.fresh.is_empty() {
            return;
        }
        self.consider(doc, parent);
        for id in doc.descendants(node) {
            self.consider(doc, id);
            if self.fresh.is_empty() {
                break;
            }
        }
    }
}

impl crate::JsContext {
    pub(crate) fn set_current_script(&self, script: Option<NodeId>) {
        if let Some(s) = &self.dom {
            s.scripts.borrow_mut().current = script;
        }
    }

    /// Scripts and module preload links newly connected by script, with the force-async flag for scripts.
    /// Each element is handed off only once, even when moved or reattached.
    pub fn take_inserted_scripts(&self) -> Vec<(NodeId, bool)> {
        self.dom.as_ref().map_or_else(Vec::new, |s| {
            std::mem::take(&mut s.scripts.borrow_mut().queued)
        })
    }
}

fn script(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    resource(this, "script")
}

fn resource(this: &JsValue, tag: &str) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, s) = this_element(this)?;
    if !read(&s, id, |d| d.is_html_element(id) && d.is_element(id, tag))? {
        return Err(illegal());
    }
    Ok((id, s))
}

fn get(this: &JsValue, tag: &str, attr: &str) -> JsResult<Option<String>> {
    let (id, s) = resource(this, tag)?;
    read(&s, id, |doc| {
        doc.element(id)
            .and_then(|el| el.attr(attr))
            .map(str::to_owned)
    })
}

macro_rules! reflect {
    ($b:ident, $tag:literal, $name:literal, $attr:literal) => {
        accessor(
            $b,
            $name,
            |this, _, _| {
                let value = get(this, $tag, $attr)?;
                if $attr == "crossorigin" && value.is_none() {
                    return Ok(JsValue::null());
                }
                let mut value = value.unwrap_or_default();
                if $attr == "crossorigin" {
                    value = if value.eq_ignore_ascii_case("use-credentials") {
                        "use-credentials"
                    } else {
                        "anonymous"
                    }
                    .into();
                } else if $attr == "referrerpolicy" {
                    value.make_ascii_lowercase();
                    if !matches!(
                        value.as_str(),
                        "no-referrer"
                            | "no-referrer-when-downgrade"
                            | "same-origin"
                            | "origin"
                            | "strict-origin"
                            | "origin-when-cross-origin"
                            | "strict-origin-when-cross-origin"
                            | "unsafe-url"
                    ) {
                        value.clear();
                    }
                }
                if matches!($attr, "src" | "href") && !value.is_empty() {
                    let (_, shared) = resource(this, $tag)?;
                    if let Ok(url) = navigation::request_url(&shared, &value) {
                        value = url.into();
                    }
                }
                Ok(JsString::from(value).into())
            },
            |this, args, ctx| {
                if $tag == "script" && $attr == "src" {
                    resource(this, $tag)?;
                    let value = args.first().cloned().unwrap_or_default();
                    let checked = trusted::compliant(
                        ctx,
                        &value,
                        trusted::Kind::ScriptUrl,
                        trusted::SCRIPT_SRC,
                    )?;
                    let value = match checked {
                        Some(s) => s.to_std_string_lossy(),
                        None => arg_string(args, 0, ctx)?,
                    };
                    // The default policy is page code: resolve the receiver again.
                    let (id, shared) = resource(this, $tag)?;
                    node::set_named_attribute(&shared, id, $attr, &value)?;
                    return Ok(JsValue::undefined());
                }
                let (id, shared) = resource(this, $tag)?;
                if $attr == "crossorigin" && args.first().is_some_and(JsValue::is_null) {
                    shared.doc_mut()?.remove_attribute(id, $attr);
                } else {
                    node::set_named_attribute(&shared, id, $attr, &arg_string(args, 0, ctx)?)?;
                }
                Ok(JsValue::undefined())
            },
        );
    };
}
macro_rules! common {
    ($b:ident, $tag:literal) => {
        reflect!($b, $tag, "type", "type");
        reflect!($b, $tag, "nonce", "nonce");
        reflect!($b, $tag, "integrity", "integrity");
        reflect!($b, $tag, "crossOrigin", "crossorigin");
        reflect!($b, $tag, "referrerPolicy", "referrerpolicy");
    };
}

macro_rules! hyperlink {
    ($b:ident,$tag:literal) => {
        reflect!($b, $tag, "rel", "rel");
        reflect!($b, $tag, "referrerPolicy", "referrerpolicy");
        reflect!($b, $tag, "hreflang", "hreflang");
        reflect!($b, $tag, "type", "type");
        reflect!($b, $tag, "ping", "ping");
        reflect!($b, $tag, "download", "download");
        reflect!($b, $tag, "target", "target");
        accessor(
            $b,
            "href",
            |this, _, _| {
                let (_, s) = resource(this, $tag)?;
                let Some(raw) = get(this, $tag, "href")? else {
                    return Ok(JsString::from("").into());
                };
                let href = navigation::font_url(&s, &raw)
                    .or_else(|| url::Url::parse(&raw).ok())
                    .map_or(raw, Into::into);
                Ok(JsString::from(href).into())
            },
            |this, args, ctx| {
                let (id, s) = resource(this, $tag)?;
                node::set_named_attribute(&s, id, "href", &arg_string(args, 0, ctx)?)?;
                Ok(JsValue::undefined())
            },
        );
    };
}
pub(super) fn anchor_members(b: &mut Builder<'_>) {
    hyperlink!(b, "a");
}
pub(super) fn area_members(b: &mut Builder<'_>) {
    hyperlink!(b, "area");
}

pub(super) fn link_members(b: &mut Builder<'_>) {
    common!(b, "link");
    reflect!(b, "link", "href", "href");
    reflect!(b, "link", "rel", "rel");
    reflect!(b, "link", "as", "as");
    reflect!(b, "link", "media", "media");
}

pub(super) fn members(b: &mut Builder<'_>) {
    common!(b, "script");
    reflect!(b, "script", "src", "src");
    macro_rules! boolean {
        ($name:literal, $attr:literal) => {
            accessor(
                b,
                $name,
                |this, _, _| {
                    let (id, s) = script(this)?;
                    let forced = $name == "async" && s.scripts.borrow().forced.contains(&id);
                    Ok((forced || get(this, "script", $attr)?.is_some()).into())
                },
                |this, args, _| {
                    let (id, s) = script(this)?;
                    if $name == "async" {
                        s.scripts.borrow_mut().forced.remove(&id);
                    }
                    if args.first().is_some_and(JsValue::to_boolean) {
                        node::set_named_attribute(&s, id, $attr, "")?;
                    } else {
                        s.doc_mut()?.remove_attribute(id, $attr);
                    }
                    Ok(JsValue::undefined())
                },
            );
        };
    }
    boolean!("async", "async");
    boolean!("defer", "defer");
    boolean!("noModule", "nomodule");
    accessor(
        b,
        "text",
        |this, _, _| {
            let (id, s) = script(this)?;
            read(&s, id, |d| {
                JsString::from(node::text_content(d, id).unwrap_or_default()).into()
            })
        },
        |this, args, ctx| {
            script(this)?;
            tree::set_text_content(this, args, ctx)
        },
    );
}
