//! `IntersectionObserver` root and scroll margins, thresholds, ratios, SVG strokes and roots,
//! through the public API (the Web Platform Tests cases in `intersection-observer/`).

use lodestone::{AllowAll, Engine, EngineConfig, Url, View, ViewConfig, ViewEvent};

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn load(html: &str) -> (View, Vec<String>) {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    let m = messages(&v.drain_events());
    (v, m)
}

fn messages(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn run(v: &mut View, src: &str) -> Vec<String> {
    assert!(v.evaluate_script(src), "scripting is on");
    messages(&v.drain_events())
}

fn one(v: &mut View, src: &str) -> String {
    let m = run(v, src);
    assert_eq!(m.len(), 1, "{m:?}");
    m[0].clone()
}

fn sample(v: &mut View) -> Vec<String> {
    v.pump(std::time::Instant::now());
    messages(&v.drain_events())
}

#[test]
fn options_margins_thresholds_delay_and_visibility_attributes() {
    big_stack(|| {
        let (mut v, _) = load("<style>body{margin:0}</style><div></div>");
        assert_eq!(
            one(
                &mut v,
                r#"
            const o = new IntersectionObserver(() => {}, {
                rootMargin: "10cm",
                scrollMargin: "10mm 3pt 2e1%",
                threshold: [1, .5, 0],
                delay: "7",
            });
            const t = new IntersectionObserver(() => {}, { trackVisibility: true, delay: 0 });
            const e = new IntersectionObserverEntry({ time: 1, rootBounds: null,
                boundingClientRect: document.body, intersectionRect: document.body,
                isIntersecting: true, isVisible: true, intersectionRatio: 1, target: document.body });
            const empty = new IntersectionObserver(() => {}, { rootMargin: "", scrollMargin: "" });
            const names = [];
            for (const opts of [{ rootMargin: "1em" }, { scrollMargin: "auto" }])
                try { new IntersectionObserver(() => {}, opts); } catch (x) { names.push(x.name); }
            console.log([
                o.rootMargin, o.scrollMargin, o.delay, o.trackVisibility,
                o.thresholds.join(), Object.isFrozen(o.thresholds),
                t.delay, t.trackVisibility, empty.rootMargin, empty.scrollMargin,
                e.isVisible, names.join(),
            ].join("|"));
            "#
            ),
            "377px 377px 377px 377px|37px 4px 20% 4px|7|false|0,0.5,1|true|100|true|0px 0px 0px 0px|0px 0px 0px 0px|true|SyntaxError,SyntaxError"
        );
    })
}

#[test]
fn document_root_margins_resolve_per_axis() {
    big_stack(|| {
        let (mut v, _) =
            load("<style>body{margin:0}</style><div id=t style='width:100px;height:100px'></div>");
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                const b = es[0].rootBounds;
                console.log([b.x, b.y, b.width, b.height].join(","));
            }, { rootMargin: "10px 20% 40% 30px" });
            io.observe(document.getElementById("t"));
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["-30,-10,510,430"]);
    })
}

#[test]
fn element_root_with_overflow_includes_its_margins() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:8px}#root{width:100px;height:200px;border:3px solid;overflow-y:scroll}\
             #target{width:100px;height:100px}</style>\
             <div id=root><div style='height:300px'></div><div id=target></div></div>",
        );
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                const e = es[0], b = e.rootBounds;
                console.log([e.isIntersecting, e.intersectionRatio, b.x, b.y, b.width, b.height].join(","));
            }, { root: root, rootMargin: "10px 20% 40% 30px" });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["false,0,-19,1,150,290"]);
        run(&mut v, "root.scrollTop = 50");
        assert_eq!(sample(&mut v), ["true,0.3,-19,1,150,290"]);
        assert!(
            run(
                &mut v,
                r#"
            const oo = new IntersectionObserver(es => {
                const b = es[0].rootBounds;
                console.log([b.x, b.y, b.width, b.height].join(","));
            }, { root: root, scrollMargin: "5px" });
            oo.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["6,6,110,210"]);
    })
}

#[test]
fn scroll_margin_grows_scroll_container_clips() {
    big_stack(|| {
        let css = "#scroller{width:100px;height:100px;overflow:hidden}\
                   #spacer{height:100px}#target{width:50px;height:50px}";
        let page = format!(
            "<style>body{{margin:0}}{css}</style><div id=scroller><div id=spacer></div><div id=target></div></div>"
        );
        let (mut v, _) = load(&page);
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                const e = es[0];
                console.log([e.isIntersecting, Math.round(e.intersectionRatio * 1000) / 1000].join(","));
            }, { scrollMargin: "1px 2px 10px 3px" });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["true,0.2"]);
    });
    big_stack(|| {
        let page = "<style>body{margin:0}#scroller{width:130px;height:130px;overflow:hidden}\
                    #inner{width:100px;height:100px;overflow:hidden}\
                    #spacer{width:50px;height:120px}#target{width:50px;height:50px}</style>\
                    <div id=scroller><div id=spacer></div><div id=inner><div id=target></div></div></div>";
        let (mut v, _) = load(page);
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                console.log(Math.round(es[0].intersectionRatio * 1000) / 1000);
            }, { scrollMargin: "10px" });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["0.4"]);
    });
    big_stack(|| {
        let page = "<style>body{margin:0}#scroller{width:100px;height:100px;overflow:hidden}\
                    #spacer{height:120px}#target{width:50px;height:50px}</style>\
                    <div id=scroller><div id=spacer></div><div id=target></div></div>";
        let (mut v, _) = load(page);
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                const e = es[0];
                console.log([e.isIntersecting, Math.round(e.intersectionRatio * 1000) / 1000].join(","));
            }, { scrollMargin: "10px" });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["false,0"]);
        run(&mut v, "scroller.scrollTop = 20");
        assert_eq!(sample(&mut v), ["true,0.2"]);
    });
    big_stack(|| {
        let page = "<div id=spacer style='height:calc(100vh + 10px)'></div>\
                    <div id=target style='width:50px;height:50px'></div>";
        let (mut v, _) = load(page);
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                console.log(Math.round(es[0].intersectionRatio * 1000) / 1000);
            }, { scrollMargin: "10px", rootMargin: "10px" });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["0.04"]);
    });
}

#[test]
fn is_intersecting_is_false_below_the_smallest_threshold() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0}#scroller{width:100px;height:100px;overflow:scroll}\
             #inner{height:800px}#target{margin-top:25px;height:50px}</style>\
             <div id=scroller><div id=inner><div id=target></div></div></div>",
        );
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                const e = es[0];
                console.log([Math.round(e.intersectionRatio * 100) / 100, e.isIntersecting].join(","));
            }, { threshold: 1 });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["1,true"]);
        run(&mut v, "scroller.scrollTop = 50");
        assert_eq!(sample(&mut v), ["0.5,false"]);
        run(&mut v, "scroller.scrollTop = 100");
        assert!(sample(&mut v).is_empty());
    });
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0}#scroller{width:100px;height:100px;overflow:scroll}\
             #spacer{height:80px}#target{height:50px}</style>\
             <div id=scroller><div id=spacer></div><div id=target></div></div>",
        );
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                const e = es[0];
                console.log([Math.round(e.intersectionRatio * 100) / 100, e.isIntersecting].join(","));
            }, { threshold: 0.5 });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["0.4,false"]);
    });
}

#[test]
fn fully_visible_boxes_have_ratio_exactly_one() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0}#target{position:absolute;left:0.88875%;\
             width:99.11125%;height:100px}</style><div id=target></div>",
        );
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                const e = es[0];
                console.log([e.intersectionRatio === 1, e.isIntersecting].join(","));
            });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["true,true"]);
    });
}

#[test]
fn svg_strokes_count_in_the_intersection_box() {
    big_stack(|| {
        let (mut v, _) = load(
            "<svg width='400' height='1000'>\
             <rect id=target x=0 y=300 width=100 height=100 stroke=green stroke-width=0 /></svg>",
        );
        assert!(
            run(
                &mut v,
                r#"
            const r = n => Math.round(n * 100) / 100;
            const io = new IntersectionObserver(es => {
                const e = es[0], b = e.boundingClientRect, i = e.intersectionRect;
                console.log([r(b.x), r(b.y), r(b.width), r(b.height),
                    r(i.x), r(i.y), r(i.width), r(i.height), e.isIntersecting].join(","));
            });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["8,308,100,100,0,0,0,0,false"]);
        run(&mut v, "target.setAttribute('stroke-width', '30')");
        assert_eq!(sample(&mut v), ["-7,293,130,130,8,293,115,7,true"]);
    });
}

#[test]
fn table_roots_use_the_border_box() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0}#root{box-sizing:border-box;overflow:scroll;\
             border:50px solid black;will-change:transform}#target{display:inline-block;\
             width:50px;height:50px}</style><table id=root><tr><td><span id=target></span></td></tr></table>",
        );
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                const e = es[0], rb = e.rootBounds, r = root.getBoundingClientRect();
                console.log([rb.x === r.x, rb.y === r.y, rb.width === r.width,
                    rb.height === r.height, e.isIntersecting, e.intersectionRatio === 1].join(","));
            }, { root });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["true,true,true,true,true,true"]);
    });
}

#[test]
fn targets_outside_the_root_containing_block_chain_do_not_intersect() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0}#root{overflow:scroll;width:100px;height:100px}\
             #target{width:50px;height:50px}</style><div id=root></div>",
        );
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                const e = es[0];
                console.log([e.isIntersecting, e.intersectionRatio].join(","));
            }, { root: root });
            io.observe(root);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["false,0"]);
        let (mut v, _) = load(
            "<style>body{margin:0}div{width:100px;height:100px}</style>\
             <div id=target></div><div id=root></div>",
        );
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                const e = es[0];
                console.log([e.isIntersecting, e.intersectionRatio].join(","));
            }, { root: root });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["false,0"]);
        let (mut v, _) = load(
            "<style>body{margin:0}#scroller{position:absolute}#target{width:50px;height:50px}</style>\
             <div id=root><div id=scroller><div id=target></div></div></div>",
        );
        assert!(
            run(
                &mut v,
                r#"
            const io = new IntersectionObserver(es => {
                console.log(es[0].isIntersecting);
            }, { root: root, scrollMargin: "10px" });
            io.observe(target);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["false"]);
    });
}
