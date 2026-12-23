//! Images with a percentage width in boxes that are as wide as their contents (CSS Box Sizing 3
//! §5.2.2), against what Chromium answers for the same page.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

const IMAGE: &str = "src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' \
                     width='400' height='20'/>\"";

/// For an `<img>` with `style` in each kind of box: the width of the box, of the image and of
/// the image's parent.
fn widths(style: &str) -> String {
    let i = format!("<img style='{style}' {IMAGE}>");
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;font:16px/20px Arial}}.f{{display:flex;width:300px}}\
         .g{{display:grid;grid-template-columns:1fr 1fr;width:300px}}.n{{width:min-content}}\
         .x{{width:max-content}}</style><main>\
         <div class=n>{i}</div><div class=x>{i}</div><div class=f>{i}<p>abc</p></div>\
         <div class=f><a>{i}</a><p>abc</p></div><div class=g><a>{i}</a><a>b</a></div>\
         <div class=n>ab{i}cd</div><table style='width:100px'><td>{i}<td>x</table>\
         <div class=f><div style='display:inline-block'><b>{i}</b></div></div></main>\
         <script>onload=()=>console.log([...document.querySelector('main').children].map(e=>{{\
           const m=e.querySelector('img');\
           return [e,m,m.parentElement].map(e=>e.offsetWidth).join('/')}}).join(' '))</script>"
    );
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let config = ViewConfig {
        width: 600,
        height: 400,
        scale_factor: 1.0,
    };
    let mut view = engine.create_view(config, Box::new(AllowAll));
    view.load_html(&html, Url::parse("https://a.test/").unwrap());
    let said = view.drain_events().into_iter().find_map(|e| match e {
        ViewEvent::Console { message, .. } => Some(message),
        _ => None,
    });
    said.unwrap_or_default()
}

#[test]
fn an_image_with_a_percentage_width_asks_for_no_width_of_its_own() {
    let shrinks = "0/0/0 400/400/400 300/300/300 300/274/274 300/150/150 18/18/18 100/82/84 \
                   300/300/300";
    let cases = [
        ("width:100%", shrinks),
        ("max-width:100%", shrinks),
        (
            "width:300px;max-width:100%",
            "0/0/0 300/300/300 300/300/300 300/274/274 300/150/150 18/18/18 100/82/84 300/300/300",
        ),
        (
            "max-width:100%;min-width:60px",
            "60/60/60 400/400/400 300/274/300 300/274/274 300/150/150 60/60/60 100/82/84 \
             300/300/300",
        ),
        (
            "width:auto",
            "400/400/400 400/400/400 300/400/300 300/400/400 300/400/400 400/400/400 \
             418/400/402 300/400/400",
        ),
    ];
    for (style, chromium) in cases {
        assert_eq!(widths(style), chromium, "{style}");
    }
}
