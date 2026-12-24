//! Convert a rule into dense internal records for its six live maps.
//! Only the stylesheet parser decides which authored entries are valid.
use super::{MAX_TEXT, illegal, quota};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
use lode_css::{
    FeatureValueType, FontFeatureValues, MAX_FEATURE_FAMILIES, MAX_FEATURE_INDEXES,
    MAX_FEATURE_NAMES,
};

pub(super) fn fields(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let read = |i: usize| -> JsResult<String> {
        let s = args
            .get(i)
            .and_then(JsValue::as_string)
            .ok_or_else(illegal)?;
        if s.len() > MAX_TEXT {
            return Err(quota(ctx));
        }
        let s = s.to_std_string_lossy();
        if s.len() > MAX_TEXT {
            return Err(quota(ctx));
        }
        Ok(s)
    };
    let text = |s: String| JsValue::from(JsString::from(s));
    match read(0)?.as_str() {
        "family" => {
            let source = read(1)?;
            let names = source
                .split(',')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .take(MAX_FEATURE_FAMILIES + 1)
                .map(str::to_owned)
                .collect::<Vec<_>>();
            Ok(text(
                FontFeatureValues::family_text(&names).ok_or_else(|| quota(ctx))?,
            ))
        }
        "key" => Ok(text(
            FontFeatureValues::key_text(&read(1)?).ok_or_else(|| quota(ctx))?,
        )),
        "parse" => {
            let Some(rule) = FontFeatureValues::from_rule_text(&read(1)?, &read(2)?) else {
                return Ok(JsValue::null());
            };
            let mut fields = vec![
                text(FontFeatureValues::family_text(&rule.families).ok_or_else(|| quota(ctx))?),
                MAX_FEATURE_NAMES.into(),
                MAX_FEATURE_INDEXES.into(),
            ];
            use FeatureValueType::*;
            for kind in [
                Annotation,
                Ornaments,
                Stylistic,
                Swash,
                CharacterVariant,
                Styleset,
            ] {
                fields.push(text(kind.as_str().to_string()));
                let mut entries = Vec::new();
                for (key, indexes) in rule.block(kind).iter() {
                    let name = FontFeatureValues::key_text(key).ok_or_else(|| quota(ctx))?;
                    let values =
                        JsArray::from_iter(indexes.iter().copied().map(JsValue::from), ctx);
                    entries.extend([text(key.to_string()), text(name), values.into()]);
                }
                fields.push(JsArray::from_iter(entries, ctx).into());
            }
            Ok(JsArray::from_iter(fields, ctx).into())
        }
        _ => Err(illegal()),
    }
}
