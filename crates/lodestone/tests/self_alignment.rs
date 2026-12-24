//! `justify-self`, `justify-items`, `align-self` and `align-items` with values that depend on a
//! direction: `left`, `right`, `self-start` and `self-end`. The expected values are those of
//! Chromium.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

/// Page scripts need the stack of the shell's main thread.
fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

#[test]
fn sides_and_own_directions_place_items() {
    let html = r#"<!DOCTYPE html><style>body{margin:0}.g{display:grid;grid-template-columns:100px 100px 100px;width:300px}.g div,.f div{width:50px;height:20px}.f{display:flex;flex-direction:column;width:200px}
.r{direction:rtl}.l{direction:ltr}.p{position:relative;width:200px;height:20px}.p div{position:absolute;left:0;right:0;width:50px;height:20px}</style>
<div class=g><div style="justify-self:right">1</div><div style="justify-self:left">2</div><div style="justify-self:self-end">3</div></div>
<div class="g r"><div style="justify-self:right">4</div><div style="justify-self:left">5</div><div class=l style="justify-self:self-start">6</div></div>
<div class="g" style="justify-items:right"><div>7</div><div style="justify-self:safe right">8</div><div style="justify-self:unsafe left">9</div></div>
<div class="g"><div class=r style="justify-self:self-start">10</div><div class=r style="justify-self:self-end">11</div><div class=r style="justify-self:start">12</div></div>
<div class="g" style="height:60px;align-items:self-end"><div>13</div><div style="align-self:self-start">14</div></div>
<div class="f"><div class=r style="align-self:self-start">15</div><div style="align-self:self-end">16</div></div>
<div class="f r"><div class=l style="align-self:self-start">17</div><div style="align-self:self-start">18</div></div>
<div class=p><div style="justify-self:right">19</div></div><div class="p r"><div style="justify-self:right">20</div></div><div class="p r"><div style="justify-self:left">21</div></div><div class="p"><div class=r style="justify-self:self-start">22</div></div>
<script>
console.log([...document.querySelectorAll('div div')].map(x => {
    const r = x.getBoundingClientRect();
    return r.x + ' ' + r.y;
}).join());
const own = getComputedStyle(document.querySelectorAll('div div')[2]).justifySelf;
const has = [['justify-self', 'safe left'], ['align-self', 'left'], ['align-items', 'self-start'],
    ['align-self', 'unsafe self-end'], ['justify-items', 'right'], ['justify-content', 'self-end'],
    ['align-content', 'self-end']].map(([k, v]) => CSS.supports(k, v));
console.log(own, has.join());
</script>"#;
    big_stack(move || {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..EngineConfig::default()
        });
        let config = ViewConfig {
            width: 800,
            height: 600,
            scale_factor: 1.0,
        };
        let mut v = engine.create_view(config, Box::new(AllowAll));
        v.load_html(html, Url::parse("https://a.test/").unwrap());
        let events = v.drain_events().into_iter();
        let log: Vec<_> = events
            .filter_map(|e| match e {
                ViewEvent::Console { message, .. } => Some(message),
                _ => None,
            })
            .collect();
        let places = "50 0,100 0,250 0,250 20,100 20,0 20,50 40,150 40,200 40,50 60,100 60,200 60,0 120,100 80,150 140,150 160,0 180,150 200,150 220,150 240,0 260,150 280";
        assert_eq!(
            log,
            [places, "self-end true,false,true,true,true,false,false"]
        );
    });
}
