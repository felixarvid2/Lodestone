//! SMIL animation values reach computed style, geometry queries and inline `<svg>` paint.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn load(body: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}svg{{display:block}}</style>{body}"),
        Url::parse("https://a.test/").unwrap(),
    );
    v.drain_events();
    v
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

#[test]
fn animated_attributes_drive_computed_style_bbox_and_length() {
    big_stack(|| {
        let mut v = load(
            r##"<style>#other { cx: 1px }</style>
          <svg id=s width="200" height="200" viewBox="0 0 200 200">
            <circle id=other cx="50" cy="50" r="1"/>
            <rect id=r x="1" y="1" width="10" height="10" fill="red">
              <animate attributeName="x" dur="2s" values="1;11" fill="freeze"/>
              <animate attributeName="width" dur="2s" values="10;20" fill="freeze"/>
              <animate attributeName="fill" dur="2s" values="red;blue" fill="freeze"/>
            </rect>
            <circle id=c cx="2" cy="2" r="1" fill="lime">
              <animate attributeName="r" dur="2s" values="1;3" fill="freeze"/>
            </circle>
            <path id=p d="M0 0 L5 0" stroke="black" fill="none">
              <animate attributeName="d" dur="2s" calcMode="discrete" fill="freeze"
                       values="M0 0 L5 0;M0 0 L10 0"/>
            </path>
          </svg>"##,
        );
        let probe = |v: &mut View, time: f64| {
            v.evaluate_script_string(&format!(
                "(()=>{{try{{\
                 const s=document.getElementById('s'),r=document.getElementById('r'),\
                 c=document.getElementById('c'),p=document.getElementById('p');\
                 s.pauseAnimations();s.setCurrentTime({time});\
                 const cs=getComputedStyle(r),cc=getComputedStyle(c),\
                 b=r.getBBox(),cb=c.getBBox();\
                 return [cs.getPropertyValue('x'),cs.getPropertyValue('fill'),\
                  cc.getPropertyValue('r'),b.x,b.width,cb.width,\
                  p.getTotalLength()].join(',')\
                 }}catch(e){{return 'ERR '+e.name+': '+e.message}}\n}})()"
            ))
        };
        assert_eq!(
            probe(&mut v, 0.5).as_deref(),
            Some("3.5px,rgb(191, 0, 64),1.5px,3.5,12.5,3,5")
        );
        assert_eq!(
            probe(&mut v, 1.5).as_deref(),
            Some("8.5px,rgb(64, 0, 191),2.5px,8.5,17.5,5,10")
        );
        // Unpausing changes no value.
        assert!(v.evaluate_script("document.getElementById('s').unpauseAnimations()"));
        assert_eq!(
            probe(&mut v, 2.0).as_deref(),
            Some("11px,rgb(0, 0, 255),3px,11,20,6,10")
        );
    });
}

#[test]
fn the_clock_redraws_inline_svg_paint() {
    big_stack(|| {
        let mut v = load(
            r##"<svg id=s width="100" height="100" viewBox="0 0 100 100">
            <rect id=r x="0" y="0" width="20" height="20" fill="#ff0000">
              <animate attributeName="width" dur="2s" values="20;80" fill="freeze"/>
              <animate attributeName="fill" dur="2s" values="#ff0000;#0000ff" fill="freeze"/>
            </rect>
            <polygon id=p points="0,50 10,50 10,60 0,60" fill="#00ff00">
              <animate attributeName="points" dur="2s" calcMode="discrete"
                       values="0,50 10,50 10,60 0,60;0,50 40,50 40,90 0,90"/>
            </polygon>
          </svg>"##,
        );
        let f = v.render();
        assert_eq!(px(&f, 10, 10), RED);
        assert_eq!(px(&f, 50, 10), WHITE);
        assert_eq!(px(&f, 30, 70), WHITE);
        let seek = |v: &mut View, t: f64| {
            assert!(v.evaluate_script(&format!(
                "document.getElementById('s').pauseAnimations();\
                 document.getElementById('s').setCurrentTime({t})"
            )));
            v.render()
        };
        let f = seek(&mut v, 1.0);
        assert_eq!(px(&f, 10, 10), [128, 0, 128, 255]);
        assert_eq!(px(&f, 45, 10), [128, 0, 128, 255]);
        assert_eq!(px(&f, 60, 10), WHITE);
        assert_eq!(px(&f, 30, 70), GREEN);
        let f = seek(&mut v, 2.0);
        assert_eq!(px(&f, 10, 10), BLUE);
        assert_eq!(px(&f, 70, 10), BLUE);
        assert_eq!(px(&f, 90, 10), WHITE);
    });
}
