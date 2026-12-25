//! `Intl` against what V8 writes with the same CLDR version (`intl/expected.txt`).
use lode_js::{JsContext, Limits, Value};
use std::time::Duration;

fn text(ctx: &mut JsContext, source: &str) -> String {
    match ctx.eval(source) {
        Ok(Value::String(s)) => s,
        other => panic!("{other:?}"),
    }
}

fn context() -> JsContext {
    let mut ctx = JsContext::new(Limits {
        deadline: Some(Duration::from_secs(120)),
        ..Limits::default()
    });
    let doc = lode_html::parse_document("<!doctype html><body>").document;
    ctx.attach_document(std::rc::Rc::new(std::cell::RefCell::new(doc)))
        .unwrap();
    ctx
}

#[test]
fn numbers_dates_lists_and_names_are_what_v8_writes() {
    let ours = text(&mut context(), include_str!("intl/cases.js"));
    let expected = include_str!("intl/expected.txt");
    let wrong: Vec<_> = ours
        .lines()
        .zip(expected.lines())
        .filter(|(a, b)| a != b)
        .take(10)
        .collect();
    assert!(wrong.is_empty(), "(ours, V8): {wrong:#?}");
    assert_eq!(ours.lines().count(), expected.lines().count());
}

/// A plural is that of the number, not that of the digits before its power of ten. imdb.com loads
/// a polyfill where `1E4 bits` comes out as `1E4 bit`.
#[test]
fn numbers_with_a_power_of_ten_have_the_plural_of_their_value() {
    let ours = text(&mut context(), include_str!("intl/notations.js"));
    let expected = include_str!("intl/notations.txt");
    let wrong: Vec<_> = ours
        .lines()
        .zip(expected.lines())
        .filter(|(a, b)| a != b)
        .collect();
    assert!(wrong.is_empty(), "(ours, V8): {wrong:#?}");
    assert_eq!(ours.lines().count(), expected.lines().count());
}

#[test]
fn numbers_keep_every_digit_and_round_as_asked() {
    let mut ctx = context();
    let mut check = |source: &str, expected: &str| {
        assert_eq!(
            text(&mut ctx, &format!("String({source})")),
            expected,
            "{source}"
        );
    };
    check(
        "123456789012345678901234567890n.toLocaleString('de')",
        "123.456.789.012.345.678.901.234.567.890",
    );
    check(
        "new Intl.NumberFormat('en',{maximumFractionDigits:20}).format('0.12345678901234567890123')",
        "0.1234567890123456789",
    );
    for (mode, expected) in [
        ("ceil", "3,-2,4,3,-2"),
        ("floor", "2,-3,3,2,-3"),
        ("expand", "3,-3,4,3,-3"),
        ("trunc", "2,-2,3,2,-2"),
        ("halfCeil", "3,-2,4,3,-2"),
        ("halfFloor", "2,-3,3,3,-2"),
        ("halfTrunc", "2,-2,3,3,-2"),
        ("halfEven", "2,-2,4,3,-2"),
    ] {
        check(
            &format!(
                "[2.5,-2.5,3.5,2.51,-2.49].map(new Intl.NumberFormat('en',{{maximumFractionDigits:0,roundingMode:'{mode}'}}).format)"
            ),
            expected,
        );
    }
    check(
        "new Intl.NumberFormat('en',{roundingIncrement:5,maximumFractionDigits:2,minimumFractionDigits:2}).format(1.23)",
        "1.25",
    );
    check("new Intl.NumberFormat('sv').format(-0)", "−0");
}

#[test]
fn locales_and_their_extensions() {
    let mut ctx = context();
    let mut check = |source: &str, expected: &str| {
        assert_eq!(
            text(&mut ctx, &format!("String({source})")),
            expected,
            "{source}"
        );
    };
    check(
        "['zh-TW','sv','iw','sh','en-Latn-GB'].map(t=>new Intl.Locale(t).maximize()+'/'+new Intl.Locale(t).minimize())",
        "zh-Hant-TW/zh-TW,sv-Latn-SE/sv,he-Hebr-IL/he,sr-Latn-RS/sr-Latn,en-Latn-GB/en-GB",
    );
    check(
        "new Intl.Locale('en-u-hc-h12-ca-gregory',{hourCycle:'h23',numeric:true})",
        "en-u-ca-gregory-hc-h23-kn",
    );
    check("new Intl.NumberFormat('en-u-nu-arab').format(123)", "١٢٣");
    check(
        "new Intl.DateTimeFormat('en-GB-u-hc-h12',{hour:'numeric',minute:'numeric'}).format(0)",
        "12:00 am",
    );
    // An unknown language, and no language at all, are English, whatever the machine speaks.
    check(
        "[new Intl.NumberFormat('tlh'),new Intl.DateTimeFormat()].map(f=>f.resolvedOptions().locale)",
        "en-US,en-US",
    );
    check(
        "new Intl.DateTimeFormat().resolvedOptions().timeZone",
        "UTC",
    );
    check(
        "['currency','unit','timeZone','numberingSystem'].map(k=>Intl.supportedValuesOf(k).length>30)",
        "true,true,true,true",
    );
}
