//! The `-webkit-` spellings of properties and values, and the names scripts read styles by.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

fn log(html: &str) -> Vec<String> {
    let html = html.to_owned();
    // Page scripts need the stack of the shell's main thread.
    let run = move || {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..EngineConfig::default()
        });
        let mut v = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
        v.load_html(&html, Url::parse("https://a.test/").unwrap());
        v.pump(std::time::Instant::now());
        let events = v.drain_events().into_iter();
        events
            .filter_map(|e| match e {
                ViewEvent::Console { message, .. } => Some(message),
                _ => None,
            })
            .collect()
    };
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

#[test]
fn a_prefixed_name_is_the_standard_property() {
    let out = log("<style>p{-webkit-transform:scale(2);-webkit-margin-start:3px;-webkit-mask-image:linear-gradient(red,red);-webkit-mask-composite:source-in;
          transition:-webkit-transform 1s}</style><p></p><script>
        const p = document.querySelector('p'), s = p.style, c = getComputedStyle(p);
        console.log(c.transform, c.webkitTransform, c.getPropertyValue('-webkit-transform'), c.marginLeft, c.maskComposite);
        s.cssText = '-webkit-box-shadow: none; -webkit-line-clamp: 2';
        s.webkitTransform = 'scale(3)'; s.WebkitOrder = 4;
        console.log(s.cssText, s.webkitTransform === s.transform, s['-webkit-order']);
        s.removeProperty('-webkit-transform');
        console.log(s.length, 'webkitTransform' in s, 'WebkitTransform' in s, 'MozTransform' in s, s.webkitLineClamp);
        console.log(CSS.supports('-webkit-appearance', 'none'), CSS.supports('(-webkit-mask: none)'), CSS.supports('-webkit-color', 'red'));
        </script>");
    assert_eq!(
        out,
        [
            "matrix(2, 0, 0, 2, 0, 0) matrix(2, 0, 0, 2, 0, 0) matrix(2, 0, 0, 2, 0, 0) 3px intersect",
            "box-shadow: none; -webkit-line-clamp: 2; transform: scale(3); order: 4; true 4",
            "3 true true false 2",
            "true true false",
        ]
    );
}

#[test]
fn a_computed_style_knows_logical_and_older_names() {
    let out = log(
        "<p style='margin:1px 2px 3px 4px;writing-mode:vertical-rl;gap:5px;overflow-wrap:anywhere'></p><script>
        const p = document.querySelector('p'), c = getComputedStyle(p);
        console.log(c.marginInlineStart, c.marginInlineEnd, c.marginBlock, c.marginBlockStart, c.webkitMarginStart);
        p.style.cssText = 'padding:1px 2px 3px 4px;direction:rtl;width:7px;gap:5px;overflow-wrap:anywhere;border-top:1px solid red';
        console.log(c.paddingInlineStart, c.paddingInline, c.inlineSize, c.gridGap, c.wordWrap, c.borderBlockStart, c.borderBlock + '|');
        console.log('marginInlineStart' in p.style, [...c].includes('color'), [...c].length === c.length);
        </script>",
    );
    assert_eq!(
        out,
        [
            "1px 3px 2px 4px 2px 1px",
            "2px 2px 4px 7px 5px anywhere 1px solid rgb(255, 0, 0) |",
            "true true true",
        ]
    );
}

/// The widths are those of Chromium.
#[test]
fn a_box_can_fill_what_holds_it() {
    let out = log(
        "<style>.w{width:300px}.w *{margin:0 5px;padding:0 3px;border:1px solid}</style><div class=w>
        <i style='display:inline-block;width:-webkit-fill-available'></i>
        <b style='display:block;width:50px;min-width:stretch'></b><u style='display:block;width:900px;max-width:-webkit-fill-available'></u>
        <img style='width:stretch;height:9px;display:block' src='data:image/gif;base64,R0lGODlhAQABAAAAACw='><table style='width:stretch'></table>
        <s style='float:left;width:stretch;box-sizing:border-box'></s>
        <em style='display:-webkit-flex;width:-webkit-max-content;-webkit-justify-content:center'></em></div>
        <script>const w = document.querySelectorAll('.w > *');
        console.log([...w].map(e => e.offsetWidth).join(' '), getComputedStyle(w[6]).display)</script>",
    );
    assert_eq!(out, ["290 290 290 290 290 290 8 flex"]);
}
