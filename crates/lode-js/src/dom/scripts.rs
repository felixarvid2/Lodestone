//! Only explicit createElement calls in the active document produce fresh
//! scripts. Parsed fragments and inert documents never enter this registry.
//! The host takes newly connected elements at the end of a script turn.

use std::{collections::HashSet, rc::Rc};

use boa_engine::{JsResult, JsString, JsValue};
use lode_dom::{Document, NodeData, NodeId};

use super::{
    Builder, Shared, accessor, arg_string, illegal, navigation, node, read, this_element, tree,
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
}

impl Created {
    pub(super) fn created(&mut self, id: NodeId) {
        if self.count < MAX_CREATED {
            self.fresh.insert(id);
            self.forced.insert(id);
            self.count += 1;
        }
    }

    pub(super) fn consider(&mut self, doc: &Document, id: NodeId) {
        if !self.fresh.contains(&id)
            || !doc.ancestors(id).any(|p| p == doc.root())
            || doc.in_template_contents(id)
        {
            return;
        }
        let Some(el) = doc.element(id) else { return };
        if el.attr("src").is_none()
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

    /// Elements newly connected by script, with their force-async flag.
    /// Each element is handed off only once, even when moved or reattached.
    pub fn take_inserted_scripts(&self) -> Vec<(NodeId, bool)> {
        self.dom.as_ref().map_or_else(Vec::new, |s| {
            std::mem::take(&mut s.scripts.borrow_mut().queued)
        })
    }
}

fn script(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, s) = this_element(this)?;
    if !read(&s, id, |d| {
        d.is_html_element(id) && d.is_element(id, "script")
    })? {
        return Err(illegal());
    }
    Ok((id, s))
}

fn get(this: &JsValue, attr: &str) -> JsResult<Option<String>> {
    let (id, s) = script(this)?;
    read(&s, id, |doc| {
        doc.element(id)
            .and_then(|el| el.attr(attr))
            .map(str::to_owned)
    })
}

pub(super) fn members(b: &mut Builder<'_>) {
    macro_rules! reflect {
        ($name:literal, $attr:literal) => {
            accessor(
                b,
                $name,
                |this, _, _| {
                    let value = get(this, $attr)?;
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
                    if $attr == "src" && !value.is_empty() {
                        let (_, shared) = script(this)?;
                        if let Ok(url) = navigation::request_url(&shared, &value) {
                            value = url.into();
                        }
                    }
                    Ok(JsString::from(value).into())
                },
                |this, args, ctx| {
                    let (id, shared) = script(this)?;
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
    reflect!("src", "src");
    reflect!("type", "type");
    reflect!("nonce", "nonce");
    reflect!("integrity", "integrity");
    reflect!("crossOrigin", "crossorigin");
    reflect!("referrerPolicy", "referrerpolicy");
    macro_rules! boolean {
        ($name:literal, $attr:literal) => {
            accessor(
                b,
                $name,
                |this, _, _| {
                    let (id, s) = script(this)?;
                    let forced = $name == "async" && s.scripts.borrow().forced.contains(&id);
                    Ok((forced || get(this, $attr)?.is_some()).into())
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
