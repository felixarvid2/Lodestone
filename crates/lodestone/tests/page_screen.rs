use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig};

#[test]
fn page_rules_leave_screen_pixels_unchanged() {
    let e = Engine::new(EngineConfig::default());
    let render = |css: &str| {
        let mut v = e.create_view(ViewConfig::default(), Box::new(AllowAll));
        v.load_html(
            &format!(
                r#"<!doctype html><style>
            body{{margin:0}} {css}
            div{{width:80px;height:40px;background:red}}
        </style><div>Test</div>"#
            ),
            Url::parse("https://a.test/").unwrap(),
        );
        v.render().rgba
    };
    let ordinary = render("");
    assert_eq!(&ordinary[..4], &[255, 0, 0, 255]);
    let with_page = render(
        r#"@page :first { size: landscape; margin: 35mm;
        @top-left { content: "title"; color:blue } }
        @page { size: 4in 6in; margin: 5cm; background: green }"#,
    );
    assert!(ordinary == with_page);
}
