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

#[test]
fn math_functions_serialize_in_canonical_order() {
    let mut wrong = Vec::new();
    for (name, written, text) in [
        // Sum order: number, percentage, then dimensions alphabetically by unit.
        (
            "width",
            "calc(10px + 1vmin + 10%)",
            "calc(10% + 10px + 1vmin)",
        ),
        ("width", "calc(10px + 1vmin)", "calc(10px + 1vmin)"),
        ("width", "calc(10px + 1em)", "calc(1em + 10px)"),
        ("width", "calc(1vmin - 10px)", "calc(-10px + 1vmin)"),
        ("width", "calc(-10px + 1em)", "calc(1em - 10px)"),
        ("width", "calc(-10px)", "calc(-10px)"),
        ("width", "calc(1vh + 2px + 3%)", "calc(3% + 2px + 1vh)"),
        (
            "width",
            "calc(15vw + 16vmin - 17vh)",
            "calc(-17vh + 16vmin + 15vw)",
        ),
        (
            "width",
            "calc(1em + 1.27cm + 13% + 3em)",
            "calc(13% + 4em + 48px)",
        ),
        ("width", "calc(4vmin + 0pt)", "calc(0px + 4vmin)"),
        ("width", "calc(4vmin + 0pt + 3pc)", "calc(48px + 4vmin)"),
        ("width", "calc(100% - 100% + 1em)", "calc(0% + 1em)"),
        ("width", "calc(10px + 0px)", "calc(10px)"),
        ("width", "calc(10% + 0%)", "calc(10%)"),
        ("width", "calc(1px + 1%)", "calc(1% + 1px)"),
        ("width", "calc(25.4q + 1vh + 12%)", "calc(12% + 24px + 1vh)"),
        (
            "width",
            "calc(9pt + calc(9rem + 10px))",
            "calc(22px + 9rem)",
        ),
        ("width", "calc(5pt + 5em + 4pt + 3em)", "calc(8em + 12px)"),
        ("width", "calc(100% + 1em - 100%)", "calc(0% + 1em)"),
        ("width", "calc(1vh - 7px)", "calc(-7px + 1vh)"),
        ("width", "calc(2 * (10px - 1rem))", "calc(20px - 2rem)"),
        ("width", "calc(1vmin - 14%)", "calc(-14% + 1vmin)"),
        ("width", "calc(-8px + 9em + 1vh)", "calc(9em - 8px + 1vh)"),
        (
            "width",
            "calc(1pc + 1in + 1vh + 10%)",
            "calc(10% + 112px + 1vh)",
        ),
        ("width", "calc(1em + 1px + 1%)", "calc(1% + 1em + 1px)"),
        // Nested calc() is flattened and absolute units become px.
        ("left", "calc(20px + calc(80px))", "calc(100px)"),
        ("left", "calc(calc(100px))", "calc(100px)"),
        ("left", "calc(calc(2) * calc(50px))", "calc(100px)"),
        ("left", "calc(calc(150px*2/3))", "calc(100px)"),
        (
            "left",
            "calc(calc(2 * calc(calc(3)) + 4) * 10px)",
            "calc(100px)",
        ),
        ("left", "calc(50px + calc(40%))", "calc(40% + 50px)"),
        (
            "border",
            "calc(calc(10px)) solid pink",
            "calc(10px) solid pink",
        ),
        (
            "background-position",
            "calc(2px + 3px) calc(4px + 5px)",
            "calc(5px) calc(9px)",
        ),
        (
            "background-position",
            "calc(6px + 21%) calc(7em + 22%)",
            "calc(21% + 6px) calc(22% + 7em)",
        ),
        (
            "border-block-start-width",
            "calc(10px - 0.5em)",
            "calc(-0.5em + 10px)",
        ),
        (
            "border-block-width",
            "medium calc(10px + 0.5em)",
            "medium calc(0.5em + 10px)",
        ),
        // Products, quotients and the simplification of numeric operations.
        ("width", "calc(2 * (10px + 1rem))", "calc(20px + 2rem)"),
        ("width", "calc((10px + 1rem) / 2)", "calc(5px + 0.5rem)"),
        ("width", "calc((2 * (1px + 1em)))", "calc(2em + 2px)"),
        ("width", "calc(1px * 2 + 3px)", "calc(5px)"),
        ("width", "calc(1em * 2 + 2em)", "calc(4em)"),
        ("width", "calc(5ex - 9ex)", "calc(-4ex)"),
        ("width", "calc(1in - 96px)", "calc(0px)"),
        ("width", "calc(4 * 3px + 4pc / 8)", "calc(20px)"),
        ("width", "calc(-80px + 25.4mm)", "calc(16px)"),
        ("width", "calc(10px*2/5)", "calc(4px)"),
        ("width", "calc(1px - 2px - 3px)", "calc(-4px)"),
        ("width", "calc(1px - (2px - 3px))", "calc(2px)"),
        ("width", "calc(-1 * (1px + 2px))", "calc(-3px)"),
        ("width", "calc(1px * 0)", "calc(0px)"),
        ("width", "calc(1in - 96px + 2em)", "calc(2em + 0px)"),
        ("width", "calc(1px / 2 * 4)", "calc(2px)"),
        ("width", "-webkit-calc(2px + 3px)", "calc(5px)"),
        (
            "transform",
            "translateX(calc(1px + 2px))",
            "translateX(calc(3px))",
        ),
        // min(), max(), clamp() fold when their arguments compare, and their argument
        // calculations lose an inner calc().
        (
            "width",
            "min(180px, calc(-24px + 80vw))",
            "min(180px, -24px + 80vw)",
        ),
        ("width", "min(10px, 20%)", "min(10px, 20%)"),
        ("width", "clamp(10px, 50%, 20px)", "clamp(10px, 50%, 20px)"),
        (
            "width",
            "clamp(1px, calc(2px + 1em), 3px)",
            "clamp(1px, 1em + 2px, 3px)",
        ),
        ("width", "min(1px, 2px)", "calc(1px)"),
        ("width", "max(1in, 2px)", "calc(96px)"),
        ("width", "clamp(1px, 5px, 3px)", "calc(3px)"),
        ("width", "min(1em, 2em)", "min(1em, 2em)"),
        ("width", "min(1px, 2px, calc(3px + 4px))", "calc(1px)"),
        ("width", "calc(min(1px, 2px) + 1px)", "calc(2px)"),
        (
            "width",
            "calc(2 * (min(10px, 20%) + max(1rem, 2%)))",
            "calc(2 * (min(10px, 20%) + max(1rem, 2%)))",
        ),
        (
            "width",
            "calc((min(10px, 20%) + max(1rem, 2%)) * 2)",
            "calc(2 * (min(10px, 20%) + max(1rem, 2%)))",
        ),
        ("width", "calc(1 * min(1px, 2em))", "min(1px, 2em)"),
        ("width", "calc(min(1px, 2em) / 1)", "min(1px, 2em)"),
        (
            "width",
            "calc(0px + min(1px, 2em))",
            "calc(0px + min(1px, 2em))",
        ),
        (
            "width",
            "calc(0px - 1 * (min(20%, 20px) - 10px))",
            "calc(10px - min(20%, 20px))",
        ),
        // Other math functions simplify their numeric arguments.
        ("transition-duration", "calc(1s + 500ms)", "calc(1.5s)"),
        ("transition-duration", "min(1s, 2s)", "calc(1s)"),
        ("width", "calc(abs(-2px))", "calc(2px)"),
        ("width", "calc(round(5.4, 1)*1px)", "calc(5px)"),
        ("width", "calc(pow(2, 3) * 1px)", "calc(8px)"),
        ("width", "calc(mod(7px, 4px))", "calc(3px)"),
        ("opacity", "calc(sin(0deg) + cos(0deg))", "calc(1)"),
    ] {
        let mut style = InlineStyle::default();
        if !style.set(name, written, "") {
            wrong.push(format!("{name}: {written} was not accepted"));
            continue;
        }
        if style.value(name) != text {
            wrong.push(format!("{name}: {written} gave {}", style.value(name)));
            continue;
        }
        // The canonical text is a fixed point and parses back to itself.
        assert!(!style.set(name, text, ""), "{name}: {text}");
        let again = InlineStyle::parse(&style.css_text()).unwrap();
        assert_eq!(again.css_text(), style.css_text(), "{name}: {text}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn math_outside_the_canonical_parser_falls_back_without_panicking() {
    for text in [
        "calc(NaN * 1px)",
        "calc(infinity * 1px)",
        "calc(1px + var(--x))",
        "calc(1px + 2px",
        "calc(1px +)",
        "min(1px, )",
        "calc(1px + 2foo)",
    ] {
        let mut style = InlineStyle::default();
        if style.set("width", text, "") {
            // Whatever the parser keeps must still be a bounded string and a fixed point.
            let kept = style.value("width").into_owned();
            let mut again = InlineStyle::default();
            again.set("width", &kept, "");
            assert_eq!(again.value("width"), kept, "{text}");
        }
    }
}

#[test]
fn math_functions_serialize_infinite_and_nan_values() {
    let mut wrong = Vec::new();
    for (name, written, text) in [
        ("opacity", "calc(NaN)", "calc(NaN)"),
        ("opacity", "calc(infinity)", "calc(infinity)"),
        ("opacity", "calc(-infinity)", "calc(-infinity)"),
        ("opacity", "calc(1 * NaN)", "calc(NaN)"),
        ("opacity", "calc(1 * nan)", "calc(NaN)"),
        ("opacity", "calc(1 * infinity / infinity)", "calc(NaN)"),
        ("opacity", "calc(1 * 0 * infinity)", "calc(NaN)"),
        ("opacity", "calc(1 * (infinity + -infinity))", "calc(NaN)"),
        ("opacity", "calc(1 * (infinity - infinity))", "calc(NaN)"),
        ("opacity", "calc(1 * infinity)", "calc(infinity)"),
        ("opacity", "calc(1 * -infinity)", "calc(-infinity)"),
        ("opacity", "calc(1 * iNFinIty)", "calc(infinity)"),
        (
            "opacity",
            "calc(1 * (infinity + infinity))",
            "calc(infinity)",
        ),
        (
            "opacity",
            "calc(1 * (-infinity + -infinity))",
            "calc(-infinity)",
        ),
        ("opacity", "calc(1 * 1/infinity)", "calc(0)"),
        ("opacity", "calc(1 * infinity * infinity)", "calc(infinity)"),
        (
            "opacity",
            "calc(1 * -infinity * -infinity)",
            "calc(infinity)",
        ),
        ("opacity", "calc(1 * max(INFinity*3, 0))", "calc(infinity)"),
        ("opacity", "calc(1 * min(inFInity*4, 0))", "calc(0)"),
        ("opacity", "calc(1 * max(nAn*2, 0))", "calc(NaN)"),
        ("opacity", "calc(1 * min(nan*3, 0))", "calc(NaN)"),
        (
            "opacity",
            "calc(1 * clamp(-INFINITY*20, 0, infiniTY*10))",
            "calc(0)",
        ),
        ("opacity", "calc(1 * max(NaN, min(0,10)))", "calc(NaN)"),
        ("opacity", "calc(1 * clamp(NaN, 0, 10))", "calc(NaN)"),
        ("opacity", "calc(1 * max(0, min(10, NaN)))", "calc(NaN)"),
        ("opacity", "calc(1 * clamp(0, 10, NaN))", "calc(NaN)"),
        ("opacity", "calc(1 * max(0, min(NaN, 10)))", "calc(NaN)"),
        ("opacity", "calc(1 * clamp(0, NaN, 10))", "calc(NaN)"),
        ("opacity", "round(up, infinity, 1)", "calc(infinity)"),
        ("opacity", "mod(infinity, 1)", "calc(NaN)"),
        ("opacity", "rem(infinity, 1)", "calc(NaN)"),
        (
            "transform",
            "rotate(atan2(infinity, infinity))",
            "rotate(calc(45deg))",
        ),
        (
            "opacity",
            "calc(1 * clamp(-Infinity, 0, infinity))",
            "calc(0)",
        ),
        (
            "opacity",
            "calc(1 * clamp(-inFinity, infinity, 10))",
            "calc(10)",
        ),
        ("width", "calc(1px * NaN)", "calc(NaN * 1px)"),
        ("width", "calc(1% * NaN)", "calc(NaN * 1%)"),
        ("width", "calc(1in * NaN)", "calc(NaN * 1px)"),
        ("width", "calc(1cm * NaN)", "calc(NaN * 1px)"),
        ("width", "calc(1mm * NaN)", "calc(NaN * 1px)"),
        ("width", "calc(1q * NaN)", "calc(NaN * 1px)"),
        ("width", "calc(1pt * NaN)", "calc(NaN * 1px)"),
        ("width", "calc(1pc * NaN)", "calc(NaN * 1px)"),
        ("width", "calc(1px * nan)", "calc(NaN * 1px)"),
        (
            "width",
            "calc(1px * infinity / infinity)",
            "calc(NaN * 1px)",
        ),
        ("width", "calc(1px * 0 * infinity)", "calc(NaN * 1px)"),
        (
            "width",
            "calc(1px * (infinity + -infinity))",
            "calc(NaN * 1px)",
        ),
        (
            "width",
            "calc(1px * (-infinity + infinity))",
            "calc(NaN * 1px)",
        ),
        (
            "width",
            "calc(1px * (infinity - infinity))",
            "calc(NaN * 1px)",
        ),
        ("width", "calc(1px * infinity)", "calc(infinity * 1px)"),
        ("width", "calc(1px * -infinity)", "calc(-infinity * 1px)"),
        ("width", "calc(1% * infinity)", "calc(infinity * 1%)"),
        ("width", "calc(1% * -infinity)", "calc(-infinity * 1%)"),
        ("width", "calc(1px * iNFinIty)", "calc(infinity * 1px)"),
        (
            "width",
            "calc(1px * (infinity + infinity))",
            "calc(infinity * 1px)",
        ),
        (
            "width",
            "calc(1px * (-infinity + -infinity))",
            "calc(-infinity * 1px)",
        ),
        ("width", "calc(1px * 1/infinity)", "calc(0px)"),
        (
            "width",
            "calc(1px * infinity * infinity)",
            "calc(infinity * 1px)",
        ),
        (
            "width",
            "calc(1px * -infinity * -infinity)",
            "calc(infinity * 1px)",
        ),
        (
            "width",
            "calc(1 * max(INFinity*3px, 0px))",
            "calc(infinity * 1px)",
        ),
        ("width", "calc(1 * min(inFInity*4px, 0px))", "calc(0px)"),
        ("width", "calc(1 * max(nAn*2px, 0px))", "calc(NaN * 1px)"),
        ("width", "calc(1 * min(nan*3px, 0px))", "calc(NaN * 1px)"),
        (
            "width",
            "calc(1 * clamp(-INFINITY*20px, 0px, infiniTY*10px))",
            "calc(0px)",
        ),
        (
            "width",
            "calc(1px * max(0, min(10, NaN)))",
            "calc(NaN * 1px)",
        ),
        ("width", "calc(1px * clamp(NaN, 0, 10))", "calc(NaN * 1px)"),
        (
            "width",
            "calc(1 * min(NaN * 1pt, NaN * 1cm))",
            "calc(NaN * 1px)",
        ),
        (
            "width",
            "calc(1 * max(NaN * 1cm, NaN * 2Q))",
            "calc(NaN * 1px)",
        ),
        (
            "width",
            "calc(1 * min(NaN * 2px, NaN * 4em))",
            "calc(1 * min(NaN * 1px, NaN * 1em))",
        ),
        (
            "width",
            "calc(1 * clamp(NaN * 2em, NaN * 4px, NaN * 8pt))",
            "calc(1 * clamp(NaN * 1em, NaN * 1px, NaN * 1px))",
        ),
        (
            "transform",
            "rotate(calc(1deg * NaN))",
            "rotate(calc(NaN * 1deg))",
        ),
        (
            "transform",
            "rotate(calc(1rad * infinity))",
            "rotate(calc(infinity * 1deg))",
        ),
        (
            "transform",
            "rotate(calc(1deg * 1/infinity))",
            "rotate(calc(0deg))",
        ),
        ("transition-duration", "calc(1s * NaN)", "calc(NaN * 1s)"),
        ("transition-duration", "calc(1ms * NaN)", "calc(NaN * 1s)"),
        (
            "transition-duration",
            "calc(1s * infinity)",
            "calc(infinity * 1s)",
        ),
        ("transition-duration", "calc(1s * 1/infinity)", "calc(0s)"),
        ("opacity", "pow(1,1)", "calc(1)"),
        ("opacity", "hypot(1)", "calc(1)"),
        ("opacity", "sqrt(1)", "calc(1)"),
        ("opacity", "calc(pow(1,1) - 0.5)", "calc(0.5)"),
        ("opacity", "calc(hypot(1) * 0.5)", "calc(0.5)"),
        ("opacity", "calc(sqrt(1) - 1)", "calc(0)"),
        ("letter-spacing", "hypot(2px, 40%)", "hypot(2px, 40%)"),
        (
            "background-image",
            "image-set(url(\"\") calc(1x * NaN))",
            "image-set(url(\"\") calc(NaN * 1dppx))",
        ),
        (
            "background-image",
            "image-set(url(\"\") calc(1dppx * infinity / infinity))",
            "image-set(url(\"\") calc(NaN * 1dppx))",
        ),
        (
            "background-image",
            "image-set(url(\"\") calc(1dppx * 0 * infinity))",
            "image-set(url(\"\") calc(NaN * 1dppx))",
        ),
        (
            "background-image",
            "image-set(url(\"\") calc(1dppx * infinity))",
            "image-set(url(\"\") calc(infinity * 1dppx))",
        ),
        (
            "background-image",
            "image-set(url(\"\") calc(1dppx * -infinity))",
            "image-set(url(\"\") calc(-infinity * 1dppx))",
        ),
        (
            "background-image",
            "image-set(url(\"\") calc(1dppx * 1/infinity))",
            "image-set(url(\"\") calc(0dppx))",
        ),
    ] {
        let mut style = InlineStyle::default();
        if !style.set(name, written, "") {
            wrong.push(format!("{name}: {written} was not accepted"));
            continue;
        }
        if style.value(name) != text {
            wrong.push(format!("{name}: {written} gave {}", style.value(name)));
            continue;
        }
        // The canonical text is a fixed point and parses back to itself.
        assert!(!style.set(name, text, ""), "{name}: {text}");
        let again = InlineStyle::parse(&style.css_text()).unwrap();
        assert_eq!(again.css_text(), style.css_text(), "{name}: {text}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
