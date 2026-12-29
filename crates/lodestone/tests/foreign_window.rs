//! What a document has of a window of another origin.

use super::iframe_scripts::{HTML, big_stack, console, errors, page, run_lines, srcdoc};

/// `expected.txt` is what Chromium answers, but for two lines where HTML says another thing: the
/// name of a frame is `in` the window, and its prototype can be set to the `null` it is.
#[test]
fn a_window_of_another_origin_has_what_html_gives_it() {
    big_stack(|| {
        let mock = page(
            "<script>onmessage = e => console.log(e.data)</script><p id=p>x</p>
             <iframe name=one></iframe><iframe src='https://b.test/f' name=two></iframe>
             <iframe name=one></iframe><iframe name=addEventListener></iframe>
             <iframe name=closed></iframe>",
        );
        let probe = include_str!("foreign_window/probe.js");
        let html = format!("<!doctype html><script>{probe}</script>");
        mock.respond("https://b.test/f", 200, &[HTML], html.as_bytes());
        let (_v, events) = run_lines(mock, 1);
        assert!(errors(&events).is_empty(), "{events:?}");
        let ours = console(&events)[0];
        let expected = include_str!("foreign_window/expected.txt");
        let wrong: Vec<_> = (ours.lines().zip(expected.lines()))
            .filter(|(a, b)| a != b)
            .collect();
        assert!(wrong.is_empty(), "(ours, expected): {wrong:#?}");
        assert_eq!(ours.lines().count(), expected.lines().count());
    });
}

/// How a script in a frame finds the window that answers for the user's consent: a frame there has
/// a known name. Those that cannot be asked are passed by.
#[test]
fn a_frame_finds_the_window_that_has_a_frame_with_a_name() {
    big_stack(|| {
        let find = "<script>
            let w = window, found = null, steps = 0;
            for (;;) {
                try { if (w.frames.__locator) { found = w; break } } catch (e) { steps++ }
                if (w === top) break;
                w = w.parent;
            }
            console.log(found === top, steps);
        </script>";
        let between = srcdoc(&format!(
            "<iframe sandbox=allow-scripts srcdoc=\"{}\"></iframe>",
            srcdoc(find)
        ));
        let mock = page(&format!(
            "<iframe name=__locator></iframe><iframe sandbox=allow-scripts srcdoc=\"{between}\"></iframe>"
        ));
        let (_v, events) = run_lines(mock, 1);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["true 1"]);
    });
}

/// It would be wrong to say that they are of another origin.
#[test]
fn windows_that_are_gone_or_empty_are_not_said_to_be_foreign() {
    big_stack(|| {
        let mock = page(
            "<iframe sandbox=allow-same-origin></iframe><iframe src='https://b.test/f'></iframe><script>
             onload = () => {
                const t = f => { try { return String(f()) } catch (e) { return e.name } };
                const [empty, other] = document.querySelectorAll('iframe');
                const w = empty.contentWindow, o = other.contentWindow;
                console.log(t(() => w.document.nodeType), t(() => w.foo), t(() => 'foo' in w), t(() => o.foo));
                console.log('shown', o);
                other.remove();
                console.log(t(() => o.foo), o.closed, t(() => o.document));
             }</script>",
        );
        mock.respond("https://b.test/f", 200, &[HTML], b"<p>x");
        let (_v, events) = run_lines(mock, 3);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            [
                "9 undefined false SecurityError",
                "shown [unprintable]",
                "undefined true undefined"
            ]
        );
    });
}
