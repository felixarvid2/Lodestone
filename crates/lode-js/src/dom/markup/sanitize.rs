//! Sanitize the parser's isolated tree once, without an HTML serialization round-trip.
use super::{Document, MAX_DOC_NODES, MAX_TREE_DEPTH, NodeData, NodeId, Shared};
use crate::dom::{events, illegal, this_element, type_error};
use boa_engine::{Context, JsResult, JsValue};
use serde_json::Value;

// The baseline admits only HTML elements and non-namespaced attributes.
// A dictionary naming a foreign node must never match an HTML namesake.
fn element_rule<'a>(config: &'a Value, key: &str, name: &str) -> Option<&'a Value> {
    config[key].as_array()?.iter().find(|v| {
        *v == name || (v["name"] == name && v["namespace"] == "http://www.w3.org/1999/xhtml")
    })
}

fn listed_attr(config: &Value, key: &str, name: &str) -> bool {
    config[key].as_array().is_some_and(|list| {
        list.iter()
            .any(|v| v == name || (v["name"] == name && v["namespace"].is_null()))
    })
}

fn allowed_attr(c: &Value, local: &Value, k: &str, v: &str) -> bool {
    if k.starts_with("on")
        || k.contains(':')
        || matches!(
            k,
            "style"
                | "srcdoc"
                | "is"
                | "xmlns"
                | "srcset"
                | "ping"
                | "nonce"
                | "http-equiv"
                | "shadowrootmode"
                | "autofocus"
        )
        || listed_attr(c, "removeAttributes", k)
        || listed_attr(local, "removeAttributes", k)
    {
        return false;
    }
    let data = k.starts_with("data-");
    let restricted = !c["attributes"].is_null() || !local["attributes"].is_null();
    if (restricted || data)
        && !(data && c["dataAttributes"] == true)
        && !listed_attr(c, "attributes", k)
        && !listed_attr(local, "attributes", k)
    {
        return false;
    }
    if matches!(
        k,
        "href"
            | "src"
            | "action"
            | "formaction"
            | "poster"
            | "background"
            | "cite"
            | "data"
            | "longdesc"
            | "usemap"
            | "lowsrc"
            | "dynsrc"
    ) {
        let normalized: String = v
            .chars()
            .filter(|c| !c.is_ascii_control() && *c != ' ')
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if let Some((scheme, _)) = normalized.split_once(':')
            && !scheme.contains(['/', '?', '#'])
            && !matches!(scheme, "https" | "http" | "mailto" | "tel")
        {
            return false;
        }
    }
    true
}

pub(super) fn clean(shared: &Shared, d: &mut Document, root: NodeId, c: &Value) -> JsResult<()> {
    super::validate(shared, d, root, MAX_TREE_DEPTH, MAX_DOC_NODES - 1)?;
    let document = d.root() == root;
    // Inspect descendants first. Children unwrapped into an allowed parent are already clean.
    let nodes: Vec<_> = d.descendants(root).skip(1).collect();
    for n in nodes.into_iter().rev() {
        match d.data(n) {
            NodeData::Comment(v)
                if c["comments"] != true || v.contains("--") || v.contains(['<', '>']) =>
            {
                d.detach(n)
            }
            NodeData::ProcessingInstruction { .. } => d.detach(n),
            NodeData::Element(el) => {
                let k = el.name.as_str();
                let structural = document && matches!(k, "html" | "head" | "body");
                if !d.is_html_element(n)
                    || k.contains('-')
                    || matches!(
                        k,
                        "script"
                            | "iframe"
                            | "object"
                            | "embed"
                            | "base"
                            | "link"
                            | "meta"
                            | "style"
                            | "noscript"
                            | "noembed"
                            | "noframes"
                            | "xmp"
                            | "plaintext"
                            | "frame"
                            | "frameset"
                            | "applet"
                            | "title"
                            | "textarea"
                            | "template"
                    )
                {
                    d.detach(n);
                    continue;
                }
                if !structural && element_rule(c, "replaceWithChildrenElements", k).is_some() {
                    if let Some(parent) = d.node(n).parent() {
                        while let Some(child) = d.first_dom_child(n) {
                            d.insert_before(parent, child, Some(n))
                                .map_err(|e| super::tree::dom_error(shared, e))?;
                        }
                    }
                    d.detach(n);
                    continue;
                }
                let local = element_rule(c, "elements", k);
                if !structural
                    && (element_rule(c, "removeElements", k).is_some()
                        || (!c["elements"].is_null() && local.is_none()))
                {
                    d.detach(n);
                    continue;
                }
                let rule = local.unwrap_or(&Value::Null);
                let remove: Vec<_> = el
                    .attrs
                    .iter()
                    .filter(|a| !allowed_attr(c, rule, &a.name, &a.value))
                    .map(|a| a.name.clone())
                    .collect();
                for a in remove {
                    d.remove_attribute(n, &a);
                }
            }
            _ => {}
        }
    }
    Ok(())
}
pub(in crate::dom) fn apply(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let [target, value, config, ..] = args else {
        return Err(illegal());
    };
    let page = events::shared_of(ctx)?;
    let input = super::markup(&page, value, false, None, ctx)?;
    let config = config
        .as_string()
        .filter(|s| s.len() <= 16384)
        .ok_or_else(illegal)?;
    let c: Value = serde_json::from_str(&config.to_std_string_lossy())
        .map_err(|_| type_error("Invalid sanitizer configuration"))?;
    if target.is_null() {
        let mut d = lode_html::parse(&input);
        let root = d.root();
        clean(&page, &mut d, root, &c)?;
        return super::inert(ctx, d);
    }
    let (id, s) = this_element(target)?;
    {
        let d = s.doc()?;
        if !d.is_html_element(id)
            || d.element(id).is_some_and(|e| {
                matches!(
                    e.name.as_str(),
                    "script"
                        | "style"
                        | "iframe"
                        | "noscript"
                        | "xmp"
                        | "noembed"
                        | "noframes"
                        | "plaintext"
                )
            })
        {
            return Err(s.exc("NotSupportedError", "Unsafe markup context"));
        }
    }
    super::replace(&s, id, super::Change::Inner, &input, Some(&c), true)?;
    Ok(JsValue::undefined())
}
