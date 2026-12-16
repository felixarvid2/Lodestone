//! RadioNodeList.value reads the live list without consulting a page iterator,
//! input accessors, or a potentially shadowed collection length.
use super::*;
use boa_engine::JsString;
use lode_dom::forms::{self, InputType};

pub(in crate::dom) fn value(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let list = args.first().ok_or_else(illegal)?;
    // Validate the receiver before conversion and release the borrow while
    // the page can change the form. Recompute the list after conversion.
    let target = this_collection(list, ctx)?;
    {
        let c = target.downcast_ref::<Collection>().ok_or_else(illegal)?;
        if !matches!(
            c.src,
            Source::Html {
                kind: HtmlList::Radios(_),
                ..
            }
        ) {
            return Err(illegal());
        }
    }
    let input = args.get(1).map(|v| v.to_string(ctx)).transpose()?;
    let (shared, matched) = {
        let c = target.downcast_ref::<Collection>().ok_or_else(illegal)?;
        let matched = c.read(|d| {
            c.src.iter(d).find_map(|node| {
                let element = d.element(node)?;
                if forms::input_type(element) != Some(InputType::Radio) {
                    return None;
                }
                let value = JsString::from(element.attr("value").unwrap_or("on"));
                let found = match &input {
                    Some(wanted) => *wanted == value,
                    None => forms::checkedness(d, node),
                };
                found.then_some((node, value))
            })
        })?;
        (c.shared.clone(), matched)
    };
    if input.is_some() {
        if let Some((id, _)) = matched {
            shared.doc_mut()?.set_input_checked(id, true);
            crate::dom::observer::after_mutation(ctx)?;
        }
        Ok(JsValue::undefined())
    } else {
        Ok(matched.map(|(_, v)| v).unwrap_or_default().into())
    }
}
