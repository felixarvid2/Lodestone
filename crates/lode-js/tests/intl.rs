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
        "new Intl.DateTimeFormat('en-GB-u-hc-h12',{hour:'numeric',minute:'numeric',timeZone:'UTC'}).format(0)",
        "12:00 am",
    );
    // An unknown language, and no language at all, are English, whatever the machine speaks.
    check(
        "[new Intl.NumberFormat('tlh'),new Intl.DateTimeFormat()].map(f=>f.resolvedOptions().locale)",
        "en-US,en-US",
    );
    check(
        "['currency','unit','timeZone','numberingSystem'].map(k=>Intl.supportedValuesOf(k).length>30)",
        "true,true,true,true",
    );
}

/// What a page writes without naming a zone, on a machine in each of these. The zone comes from the
/// environment, so each runs in a process of its own: this test again.
#[test]
fn dates_are_in_the_zone_of_the_machine() {
    const INSIDE: &str = "LODE_TEST_ZONE";
    // `TZ`, the name, 2026-01-15T12:00Z and 2026-07-15T12:00Z, 1970-01-01 at midnight.
    let rule = ("CET-1CEST,M3.5.0,M10.5.0/3", "+01:00", "13:00", "14:00");
    let named = [
        ("UTC", "UTC", "12:00", "12:00"),
        ("Etc/UTC", "UTC", "12:00", "12:00"),
        ("Europe/Stockholm", "Europe/Stockholm", "13:00", "14:00"),
        (":Asia/Kolkata", "Asia/Kolkata", "17:30", "17:30"),
        ("America/New_York", "America/New_York", "07:00", "08:00"),
        // It was an hour ahead of what it is now, all year.
        ("Europe/London", "Europe/London", "12:00", "13:00"),
    ];
    let zones = named
        .iter()
        // The files of the zones are there on a usual Unix only.
        .filter(|_| std::path::Path::new("/usr/share/zoneinfo/Europe/London").exists())
        .chain([&rule]);
    let Ok(inside) = std::env::var(INSIDE) else {
        for (zone, ..) in zones {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "intl::dates_are_in_the_zone_of_the_machine"])
                .env("TZ", zone)
                .env(INSIDE, zone)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && text.contains("1 passed"),
                "{zone}: {text}"
            );
        }
        return;
    };
    let (_, name, winter, summer) = zones.into_iter().find(|z| z.0 == inside).unwrap();
    let mut ctx = context();
    let mut check = |source: &str, expected: &str| {
        let source = format!("String({source})");
        assert_eq!(text(&mut ctx, &source), expected, "{source}");
    };
    let zone = "new Intl.DateTimeFormat().resolvedOptions().timeZone";
    // The name of a rule without one is how far it is from UTC today.
    let today = if name.starts_with('+') && text(&mut context(), zone) == "+02:00" {
        "+02:00"
    } else {
        name
    };
    check(zone, today);
    check(
        "'machine' in new Intl.DateTimeFormat().resolvedOptions()",
        "false",
    );
    for (month, clock) in [(0, winter), (6, summer)] {
        let date = format!("new Date(Date.UTC(2026,{month},15,12))");
        let options = "{hour:'2-digit',minute:'2-digit'}";
        check(
            &format!("{date}.toLocaleTimeString('en-GB')"),
            &format!("{clock}:00"),
        );
        check(
            &format!(
                "new Intl.DateTimeFormat('en-GB',{options}).formatToParts({date}).map(p=>p.value).join('')"
            ),
            clock,
        );
        check(
            &format!(
                "new Intl.DateTimeFormat('en-GB',{options}).formatRange({date},+{date}+60000).slice(0,5)"
            ),
            clock,
        );
        check(&format!("{date}.toTimeString().slice(0,5)"), clock);
        check(
            &format!("{date}.toLocaleTimeString('en-GB',{{timeZone:'UTC'}})"),
            "12:00:00",
        );
    }
    // A birthday is on its day, whatever the rule was then.
    for year in [1950, 1970, 1975] {
        let date = format!("new Date({year},0,1).toLocaleDateString('en-GB'");
        check(&format!("{date})"), &format!("01/01/{year}"));
        if name.contains('/') {
            check(
                &format!("{date},{{timeZone:'{name}'}})"),
                &format!("01/01/{year}"),
            );
        }
    }
    check(
        "Math.abs(new Date(document.lastModified)-Date.now())<60000",
        "true",
    );
}
