//! Pages in another encoding than UTF-8: the queries of their links and the data of their forms
//! go out in it (URL "percent-encode after encoding", HTML §4.10.21.6).

use std::sync::Arc;

use lode_net::MockFetcher;

use super::iframe_scripts::{HTML, big_stack, console, errors, page, run_lines};

/// Asserts that the frame, a document with `form` in `charset`, goes to `/to` with the query
/// `want` when the page runs `script`.
#[track_caller]
fn sends(charset: &str, form: &[u8], script: &str, want: &str) {
    let mock: Arc<MockFetcher> = page(&format!(
        "<iframe id=f src='https://a.test/f'></iframe><script>let n = 0;
         f.onload = () => {{
             const w = f.contentWindow, d = f.contentDocument;
             if (n++) console.log(w.location.search);
             else {{ {script} }}
         }}</script>"
    ));
    let mut html = format!("<meta charset={charset}>").into_bytes();
    html.extend_from_slice(form);
    mock.respond("https://a.test/f", 200, &[HTML], &html);
    // Another query is a network error, after which the page may not read the address.
    mock.respond(&format!("https://a.test/to{want}"), 200, &[HTML], b"-");
    let (_, events) = run_lines(mock, 1);
    assert!(errors(&events).is_empty(), "{want}: {events:?}");
    assert_eq!(console(&events), [want]);
}

#[test]
fn a_form_sends_its_data_in_the_encoding_of_the_page() {
    big_stack(|| {
        // "blåbär" in windows-1252.
        let form = b"<form action=/to><input name=q value='bl\xE5b\xE4r'></form>";
        let submit = "d.forms[0].submit()";
        sends("iso-8859-1", form, submit, "?q=bl%E5b%E4r");
        // A character that the encoding does not have.
        let omega = "d.forms[0].q.value = 'a \\u03A9'; d.forms[0].submit()";
        sends("iso-8859-1", form, omega, "?q=a+%26%23937%3B");
        let utf8 = b"<form action=/to accept-charset='nonsense UTF-8'>
            <input name=q value='bl\xE5'><input type=hidden name=_charset_></form>";
        let want = "?q=bl%C3%A5&_charset_=UTF-8";
        sends("iso-8859-1", utf8, submit, want);
        let named = b"<form action=/to><input type=hidden name=_charset_></form>";
        sends("iso-8859-1", named, submit, "?_charset_=windows-1252");
        let kanji = b"<form action=/to><input name=q value='\x93\xFA'></form>";
        sends("shift_jis", kanji, submit, "?q=%93%FA");
    });
}

#[test]
fn the_query_of_a_reference_is_in_the_encoding_of_the_page() {
    big_stack(|| {
        // The path and the fragment are UTF-8 all the same.
        let link = b"<a href='/to?q=\xE5#\xE5'>x</a><form method=post action='/to?q=\xE5'></form>";
        for script in [
            "if (d.links[0].href === 'https://a.test/to?q=%E5#%C3%A5') d.links[0].click()",
            "w.location = d.links[0].href",
            "d.forms[0].submit()",
        ] {
            sends("iso-8859-1", link, script, "?q=%E5");
        }
    });
}
