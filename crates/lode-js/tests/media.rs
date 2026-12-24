use lode_css::Viewport;
use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};

fn run(f: impl FnOnce(&mut JsContext) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            let d = lode_html::parse_document("<body>").document;
            let mut js = JsContext::new(Limits::default());
            js.attach_document(Rc::new(RefCell::new(d))).unwrap();
            f(&mut js);
        })
        .unwrap()
        .join()
        .unwrap();
}
fn resize(js: &mut JsContext, w: f32, h: f32, dpr: f32) {
    js.set_viewport(Viewport {
        width: w,
        height: h,
        device_pixel_ratio: dpr,
    });
    js.dispatch_viewport_changes().unwrap().unwrap();
}

#[test]
fn css_media_conditions_and_event_interfaces() {
    run(|js| {
        let got=js.eval(r#"
            const m=window.matchMedia('screen and (min-width: 800px)');
            const e=new MediaQueryListEvent('change',{matches:true,media:'all'});
            [m.media,m.matches,m instanceof MediaQueryList,m instanceof EventTarget,m.onchange===null,
            matchMedia('print').matches,matchMedia('(bad: 5px)').matches,matchMedia('').matches,
            matchMedia('(orientation: landscape)').matches,matchMedia('print, (width: 800px)').matches,
            e instanceof Event,e.matches,e.media,e.isTrusted].join('|')
        "#);
        assert_eq!(got,Ok(Value::String("screen and (min-width: 800px)|true|true|true|true|false|false|true|true|true|true|true|all|false".into())));
    });
}

#[test]
fn transitions_and_real_resizes_coalesce_and_use_creation_order() {
    run(|js| {
        js.eval(r#"
            const out=[],a=matchMedia('(max-width: 600px)'),b=matchMedia('(orientation: portrait)');
            window.onresize=e=>out.push('size',e.target===window,e.isTrusted,innerWidth,innerHeight,a.matches);
            b.addEventListener('change',()=>out.push('B'),{once:true});
            const legacy=function(e){out.push('A',this===a,e.target===a,e.matches,e.media,e.isTrusted,
                e instanceof MediaQueryListEvent,e.bubbles,e.cancelable);};
            a.addListener(legacy);
            a.onchange=e=>out.push('prop',e.matches);
            window.dispatchEvent(new Event('resize'));out.length=0;
        "#).unwrap();
        js.set_viewport(Viewport {
            width: 430.,
            ..Viewport::default()
        });
        assert_eq!(
            js.eval("a.matches && out.length===0"),
            Ok(Value::Bool(true))
        );
        resize(js, 500., 650., 1.);
        assert_eq!(js.eval("out.join('|')"),Ok(Value::String("size|true|true|500|650|true|A|true|true|true|(max-width: 600px)|true|true|false|false|prop|true|B".into())));
        js.eval("out.length=0;a.removeListener(legacy);a.onchange=null;")
            .unwrap();
        resize(js, 550., 650., 1.);
        resize(js, 900., 650., 1.);
        assert!(js.dispatch_viewport_changes().is_none());
        assert_eq!(
            js.eval("out.join('|')"),
            Ok(Value::String(
                "size|true|true|550|650|true|size|true|true|900|650|false".into()
            ))
        );
    });
}

#[test]
fn resolution_can_change_without_a_resize_and_listener_exceptions_are_isolated() {
    run(|js| {
        js.eval(
            r#"
            const out=[],q=matchMedia('(min-resolution: 2dppx)');
            q.addListener(()=>{throw Error('reported')});
            q.addListener(e=>out.push(e.matches,devicePixelRatio));
            window.addEventListener('resize',()=>out.push('unexpected'));
        "#,
        )
        .unwrap();
        resize(js, 800., 600., 2.);
        assert_eq!(js.eval("out.join()"), Ok(Value::String("true,2".into())));
        assert_eq!(js.take_event_reports().errors.len(), 1);
    });
}

#[test]
fn list_cap_applies_only_to_subscriptions_and_is_reusable() {
    run(|js| {
        let got = js.eval(
            r#"
            const out=[],lists=[],fn=()=>{};
            for(let i=0;i<300;i++) matchMedia('all').matches;
            for(let i=0;i<16384;i++){const m=matchMedia('all');m.addListener(fn);lists.push(m)}
            const extra=matchMedia('print');
            try {extra.addListener(fn)} catch(e){out.push(e.name)}
            lists[0].removeListener(fn);extra.addListener(fn);
            try {matchMedia('x'.repeat(4097))} catch(e){out.push(e.name)}
            try {new MediaQueryList()} catch(e){out.push(e.name)}
            out.join()
        "#,
        );
        assert_eq!(
            got,
            Ok(Value::String(
                "QuotaExceededError,TypeError,TypeError".into()
            ))
        );
    });
}

#[test]
fn viewport_events_do_not_install_unused_media_queries_or_call_a_replaced_parent() {
    run(|js| {
        js.eval(
            r#"
            const pending=()=>typeof Object.getOwnPropertyDescriptor(window,'matchMedia').get;
            const geometryPending=()=>typeof Object.getOwnPropertyDescriptor(window,'VisualViewport').get;
            const order=[];
            window.onresize=()=>order.push(innerWidth,pending());
        "#,
        )
        .unwrap();
        resize(js, 500., 800., 1.);
        assert_eq!(
            js.eval("geometryPending()"),
            Ok(Value::String("function".into()))
        );
        assert_eq!(
            js.eval("order.join(':')"),
            Ok(Value::String("500:function".into()))
        );
        js.eval(
            r#"
            function replaced(){throw Error("unexpected page call")}
            Object.setPrototypeOf(MediaQueryList,replaced);
            Object.setPrototypeOf(MediaQueryListEvent,replaced);
            Object.setPrototypeOf(ScreenOrientation,replaced);
            const m=matchMedia('(min-width:600px)');
            m.onchange=e=>order.push(e instanceof MediaQueryListEvent,e.matches,e.isTrusted);
            screen.orientation.onchange=()=>order.push(screen.orientation.type);
        "#,
        )
        .unwrap();
        resize(js, 900., 500., 1.);
        assert_eq!(
            js.eval("order.join(':')"),
            Ok(Value::String(
                "500:function:900:undefined:landscape-primary:true:true:true".into()
            ))
        );
    });
}
