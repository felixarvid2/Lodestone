//! ProcessingInstruction pseudo-attributes. The character data is authoritative,
//! including after cloning, range edits and adoption. No parser or loader is
//! invoked to interpret markup or resolve entities.
use super::*;
use crate::dom::{MAX_ATTR_VALUE_BYTES, MAX_ATTRS_PER_ELEMENT, illegal, read};
use boa_engine::{JsString, object::builtins::JsArray};
use std::collections::HashSet;

type Attributes = Vec<(String, String)>;
const SPACE: [char; 4] = [' ', '\n', '\r', '\t'];

fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

fn reference(s: &str) -> Option<char> {
    Some(match s {
        "amp" => '&',
        "apos" => '\'',
        "gt" => '>',
        "lt" => '<',
        "quot" => '"',
        _ => {
            let number = s.strip_prefix('#')?;
            let (digits, radix) = number.strip_prefix('x').map_or((number, 10), |s| (s, 16));
            if !digits.bytes().all(|b| (b as char).is_digit(radix)) {
                return None;
            }
            char::from_u32(u32::from_str_radix(digits, radix).ok()?)?
        }
    })
}

fn decode(raw: &str) -> Option<String> {
    let mut value = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        let c = match c {
            '<' => return None,
            '&' => {
                let (name, rest) = chars.as_str().split_once(';')?;
                chars = rest.chars();
                reference(name)?
            }
            c => c,
        };
        if !xml_char(c) {
            return None;
        }
        value.push(c);
        if value.len() > MAX_ATTR_VALUE_BYTES {
            return None;
        }
    }
    Some(value)
}

// XML stylesheet PseudoAtts. A malformed entry or duplicate invalidates
// the whole list. Never return a partially parsed prefix.
fn parse(mut text: &str) -> Option<Attributes> {
    let mut entries = Vec::new();
    let mut names = HashSet::new();
    text = text.trim_start_matches(SPACE);
    while !text.is_empty() {
        let (key, rest) = text.split_once('=')?;
        let name = key.trim_end_matches(SPACE);
        if valid_element_name(name).is_err()
            || !names.insert(name)
            || entries.len() == MAX_ATTRS_PER_ELEMENT
        {
            return None;
        }
        let rest = rest.trim_start_matches(SPACE);
        let quote = rest.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
        let (value, rest) = rest[1..].split_once(quote)?;
        entries.push((name.to_owned(), decode(value)?));
        if !rest.is_empty() && !rest.starts_with(SPACE) {
            return None;
        }
        text = rest.trim_start_matches(SPACE);
    }
    Some(entries)
}

fn quota(s: &Shared) -> boa_engine::JsError {
    s.exc(
        "QuotaExceededError",
        "Processing instruction attribute limit",
    )
}

fn serialize(s: &Shared, entries: Attributes) -> JsResult<String> {
    let mut out = String::new();
    for (name, value) in entries {
        if !out.is_empty() {
            out.push(' ')
        }
        out.push_str(&name);
        out.push_str("=\"");
        for c in value.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '"' => out.push_str("&quot;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                _ => out.push(c),
            }
            if out.len() > MAX_TEXT_BYTES {
                return Err(quota(s));
            }
        }
        out.push('"');
        check_text_size(s, &out)?;
    }
    Ok(out)
}

fn receiver(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, s) = this_wrapper(this)?;
    if !read(&s, id, |d| {
        matches!(d.data(id), NodeData::ProcessingInstruction { .. })
    })? {
        return Err(illegal());
    }
    Ok((id, s))
}

fn attributes(s: &Shared, id: NodeId) -> JsResult<Attributes> {
    read(s, id, |doc| match doc.data(id) {
        NodeData::ProcessingInstruction { data, .. } => parse(data).unwrap_or_default(),
        _ => Vec::new(),
    })
}

#[derive(Clone, Copy)]
enum Action {
    Get,
    Has,
    Set,
    Remove,
    Toggle,
}

fn attribute(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
    action: Action,
) -> JsResult<JsValue> {
    receiver(this)?;
    let name = arg_string_required(args, 0, ctx, "processing instruction attribute")?;
    let value = if matches!(action, Action::Set) {
        Some(
            args.get(1)
                .ok_or_else(|| type_error("missing attribute value"))?
                .to_string(ctx)?,
        )
    } else {
        None
    };
    // Both conversions can run page code. Resolve the current owner and
    // data only after conversion, before any write.
    let (id, s) = receiver(this)?;
    if matches!(action, Action::Set | Action::Toggle) && valid_element_name(&name).is_err() {
        return Err(invalid_character(&s, "invalid XML attribute name"));
    }
    let mut entries = attributes(&s, id)?;
    let index = entries.iter().position(|(key, _)| *key == name);
    let present = index.is_some();
    let add = match action {
        Action::Get => {
            return Ok(index.map_or_else(JsValue::null, |i| {
                JsString::from(entries[i].1.as_str()).into()
            }));
        }
        Action::Has => return Ok(present.into()),
        Action::Toggle => {
            let want = args
                .get(1)
                .filter(|v| !v.is_undefined())
                .map_or(!present, JsValue::to_boolean);
            if want == present {
                return Ok(present.into());
            }
            want
        }
        Action::Remove if !present => return Ok(JsValue::undefined()),
        Action::Remove => false,
        Action::Set => true,
    };
    if add {
        let value = value.unwrap_or_default();
        if value.len() > MAX_ATTR_VALUE_BYTES {
            return Err(quota(&s));
        }
        let value = value
            .to_std_string()
            .ok()
            .filter(|v| v.chars().all(xml_char))
            .ok_or_else(|| invalid_character(&s, "invalid XML attribute value"))?;
        if value.len() > MAX_ATTR_VALUE_BYTES {
            return Err(quota(&s));
        }
        if let Some(i) = index {
            entries[i].1 = value;
        } else {
            if entries.len() >= MAX_ATTRS_PER_ELEMENT {
                return Err(quota(&s));
            }
            entries.push((name, value));
        }
    } else if let Some(i) = index {
        entries.remove(i);
    }
    let data = serialize(&s, entries)?;
    s.doc_mut()?.set_text(id, data);
    Ok(if matches!(action, Action::Toggle) {
        add.into()
    } else {
        JsValue::undefined()
    })
}

pub(super) fn members(b: &mut Builder<'_>) {
    method(b, "hasAttributes", 0, |t, _, _| {
        let (id, s) = receiver(t)?;
        Ok((!attributes(&s, id)?.is_empty()).into())
    });
    method(b, "getAttributeNames", 0, |t, _, ctx| {
        let (id, s) = receiver(t)?;
        let names = attributes(&s, id)?
            .into_iter()
            .map(|(key, _)| JsValue::from(JsString::from(key.as_str())));
        Ok(JsArray::from_iter(names, ctx).into())
    });
    method(b, "getAttribute", 1, |t, a, c| {
        attribute(t, a, c, Action::Get)
    });
    method(b, "hasAttribute", 1, |t, a, c| {
        attribute(t, a, c, Action::Has)
    });
    method(b, "setAttribute", 2, |t, a, c| {
        attribute(t, a, c, Action::Set)
    });
    method(b, "removeAttribute", 1, |t, a, c| {
        attribute(t, a, c, Action::Remove)
    });
    method(b, "toggleAttribute", 1, |t, a, c| {
        attribute(t, a, c, Action::Toggle)
    });
}
