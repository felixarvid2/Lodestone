//! The values of `element.style` as Chromium gives them (`src/inline_style/specified.rs`).
use lode_css::InlineStyle;

#[test]
fn a_specified_value_has_one_spelling() {
    let mut wrong = Vec::new();
    for (name, written, text) in [
        ("color", "RED", "red"),
        ("color", "#FFF", "rgb(255, 255, 255)"),
        ("color", "#ffffff80", "rgba(255, 255, 255, 0.5)"),
        ("color", "RGB(1 2 3)", "rgb(1, 2, 3)"),
        ("color", "hsl(120,100%,50%)", "rgb(0, 255, 0)"),
        ("color", "CurrentColor", "currentcolor"),
        ("color", "Inherit", "inherit"),
        ("color", "var( --x , RED )", "var( --x , RED )"),
        ("background-color", "Color(srgb 1 0 0)", "color(srgb 1 0 0)"),
        ("background-image", "URL( x.png )", r#"url("x.png")"#),
        ("background-image", "url('x y.png')", r#"url("x y.png")"#),
        (
            "background-image",
            "linear-gradient(to right,RED,BLUE 50%)",
            "linear-gradient(to right, red, blue 50%)",
        ),
        ("background", "RED", "red"),
        (
            "background",
            "#fff url(a.png)no-repeat",
            r#"rgb(255, 255, 255) url("a.png") no-repeat"#,
        ),
        ("width", "10PX", "10px"),
        ("width", ".5em", "0.5em"),
        ("width", "+5px", "5px"),
        ("width", "0", "0px"),
        ("width", "1e2px", "100px"),
        ("width", "CALC(50% + 1em)", "calc(50% + 1em)"),
        ("width", "min(1px,2em)", "min(1px, 2em)"),
        ("width", "AUTO", "auto"),
        ("margin", "0 auto", "0px auto"),
        ("margin", "1px 1px 1px 1px", "1px"),
        ("padding", "1px 2px 1px 2px", "1px 2px"),
        ("transform", "translate(10px,20PX)", "translate(10px, 20px)"),
        (
            "transform",
            "translateX( 10px )rotate(45DEG)",
            "translateX(10px) rotate(45deg)",
        ),
        (
            "transform",
            "translate3d(0,0,0)",
            "translate3d(0px, 0px, 0px)",
        ),
        (
            "transform",
            "TRANSLATEY(1px) scale(1.50)",
            "translateY(1px) scale(1.5)",
        ),
        (
            "transition",
            "opacity 300ms cubic-bezier(.1,.2,.3,1)",
            "opacity 300ms cubic-bezier(0.1, 0.2, 0.3, 1)",
        ),
        (
            "font",
            "bold 12px/1.5 Arial,sans-serif",
            "bold 12px / 1.5 Arial, sans-serif",
        ),
        ("font", "Caption", "caption"),
        ("font", "small-caption", "small-caption"),
        (
            "font-family",
            r#""Open Sans",Arial,'serif'"#,
            r#""Open Sans", Arial, "serif""#,
        ),
        ("font-family", "'Arial'", "Arial"),
        ("border", "1px solid RED", "1px solid red"),
        ("border", "#000 SOLID thin", "thin solid rgb(0, 0, 0)"),
        ("border", "0", "0px"),
        ("border-radius", "5px 5px", "5px"),
        ("border-radius", "1px 2px/3px", "1px 2px / 3px"),
        (
            "box-shadow",
            "0 0 5px rgba(0,0,0,.5), inset 0 1px RED",
            "rgba(0, 0, 0, 0.5) 0px 0px 5px, red 0px 1px inset",
        ),
        ("box-shadow", "None", "none"),
        ("text-shadow", "1px 1px RED", "red 1px 1px"),
        ("opacity", "50%", "0.5"),
        ("opacity", "0.50", "0.5"),
        ("z-index", "+5", "5"),
        ("flex", "1", "1 1 0%"),
        ("flex", "1 1 0", "1 1 0px"),
        ("flex", "none", "0 0 auto"),
        ("flex", "initial", "initial"),
        (
            "grid-template-columns",
            "[A]1fr minmax(10px,1fr)",
            "[A] 1fr minmax(10px, 1fr)",
        ),
        ("grid-area", "1/2/3/4", "1 / 2 / 3 / 4"),
        ("grid-area", "Main", "Main"),
        ("grid-column", "1/span 2", "1 / span 2"),
        ("content", "'x'", r#""x""#),
        ("content", "counter(Item)", "counter(Item)"),
        ("animation-name", "Fade", "Fade"),
        ("animation-name", "NONE", "NONE"),
        (
            "clip-path",
            "polygon(0 0,100% 0)",
            "polygon(0px 0px, 100% 0px)",
        ),
        (
            "filter",
            "blur(5px)brightness(.5)",
            "blur(5px) brightness(0.5)",
        ),
        ("will-change", "transform,opacity", "transform, opacity"),
        ("background-position", "center", "center center"),
        ("background-position", "0 0", "0px 0px"),
        ("background-repeat", "repeat no-repeat", "repeat-x"),
        ("overflow", "hidden hidden", "hidden"),
        ("gap", "1px 1px", "1px"),
        ("aspect-ratio", "16/9", "16 / 9"),
        ("transition-duration", "300MS", "300ms"),
        ("scale", "1 1", "1"),
        ("--X", "RED", "RED"),
    ] {
        let mut style = InlineStyle::default();
        assert!(style.set(name, written, ""), "{name}: {written}");
        if style.value(name) != text {
            wrong.push(format!("{name}: {written} gave {}", style.value(name)));
            continue;
        }
        // The text means the same, and is its own.
        assert!(!style.set(name, text, ""), "{name}: {text}");
        let again = InlineStyle::parse(&style.css_text()).unwrap();
        assert_eq!(again.css_text(), style.css_text());
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
