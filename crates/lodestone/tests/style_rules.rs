//! Rules that script puts in the sheet of a `<style>` element, as CSS-in-JS libraries do for all
//! the styles of a page. The answers are Chromium's for the same pages.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

/// What the scripts of `html` say.
fn said(html: &str) -> Vec<String> {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let config = ViewConfig {
        width: 400,
        height: 300,
        scale_factor: 1.0,
    };
    let mut view = engine.create_view(config, Box::new(AllowAll));
    view.load_html(html, Url::parse("https://a.test/").unwrap());
    view.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

/// `body` and then a script that says what each of `lines` gives. `$` finds an element, `c` its
/// computed `color`, or another property.
fn check(body: &str, lines: &[(&str, &str)]) {
    let mut script = String::from(
        "const $=q=>document.querySelector(q),c=(q,p='color')=>getComputedStyle($(q))[p];
         const say=f=>{let r;try{r=f()}catch(e){r=e.name}console.log(String(r))};",
    );
    for (line, _) in lines {
        script.push_str(&format!("say(()=>{{{line}}});\n"));
    }
    let said = said(&format!("<!DOCTYPE html>{body}<script>{script}</script>"));
    let expected: Vec<&str> = lines.iter().map(|(_, e)| *e).collect();
    assert_eq!(said, expected);
}

#[test]
fn thousands_of_rules_in_an_empty_style_element() {
    check(
        "<style></style><p class='k5 k1999'>x</p><u class=u>u</u>",
        &[
            (
                "const s=$('style').sheet;
                 for(let i=0;i<2500;i++)s.insertRule(`.k${i}{top:${i}px;position:relative}`,i);
                 return s.cssRules.length+' '+c('p','top')",
                "2500 1999px",
            ),
            // The element itself is as it was.
            (
                "return $('style').textContent+$('style').childNodes.length",
                "0",
            ),
            (
                "$('style').sheet.insertRule('.u{color:rgb(9,9,9)}',5);return c('u')",
                "rgb(9, 9, 9)",
            ),
            (
                "$('style').sheet.deleteRule(5);return c('u')",
                "rgb(0, 0, 0)",
            ),
            (
                "$('style').sheet.cssRules[1999].style.top='7px';return c('p','top')",
                "7px",
            ),
            (
                "$('style').sheet.cssRules[8].selectorText='u';return c('u','top')",
                "8px",
            ),
        ],
    );
}

#[test]
fn nothing_observes_a_rule_that_is_inserted() {
    let said = said(
        "<!DOCTYPE html><style></style><script>
        let n=0;
        new MutationObserver(m=>n+=m.length).observe(document,
            {subtree:true,childList:true,characterData:true,attributes:true});
        document.querySelector('style').sheet.insertRule('p{color:red}');
        Promise.resolve().then(()=>console.log(n));</script>",
    );
    assert_eq!(said, ["0"]);
}

#[test]
fn other_text_gives_the_element_a_new_sheet() {
    check(
        "<style>u{left:1px}</style><u>u</u>",
        &[
            (
                "window.old=$('style').sheet;old.insertRule('u{color:rgb(1,1,1)}',1);
                 return old.cssRules.length+c('u')",
                "2rgb(1, 1, 1)",
            ),
            (
                "$('style').append('u{color:rgb(4,4,4)}');
                 return $('style').sheet.cssRules.length+c('u')+($('style').sheet===old)",
                "2rgb(4, 4, 4)false",
            ),
            // The old sheet is of no element, and its rules apply to nothing.
            (
                "old.cssRules[1].style.color='red';old.insertRule('u{color:red}',2);
                 return old.ownerNode+c('u')",
                "nullrgb(4, 4, 4)",
            ),
            (
                "const s=$('style'),o=s.sheet;o.insertRule('u{color:rgb(5,5,5)}',2);s.remove();
                 document.head.append(s);return s.sheet.cssRules.length+c('u')+(o===s.sheet)",
                "2rgb(4, 4, 4)false",
            ),
            (
                "const s=$('style');s.sheet.insertRule('u{color:rgb(7,7,7)}',2);
                 const e=s.cloneNode(true);document.head.append(e);
                 return e.sheet.cssRules.length+c('u')",
                "2rgb(4, 4, 4)",
            ),
        ],
    );
}

#[test]
fn one_wrong_rule_does_not_hide_the_others_of_its_sheet() {
    check(
        "<style>p{left:1px} } .x{left:2px} q{color:rgb(1,1,1)}</style>
         <style>@media print{q{left:0}} b{color:rgb(1,2,3)</style><q>q</q><b>b</b>",
        &[
            (
                "return [...$('style').sheet.cssRules].map(r=>r.selectorText)",
                "p,q",
            ),
            (
                "$('style').sheet.insertRule('q{left:1px}',2);return c('q')",
                "rgb(1, 1, 1)",
            ),
            // What the end of the text closed stays closed when a rule comes after it.
            (
                "const s=document.styleSheets[1];s.insertRule('b{top:3px;position:relative}',2);
                 return s.cssRules.length+c('b')+c('b','top')",
                "3rgb(1, 2, 3)3px",
            ),
            (
                "const s=document.styleSheets[1];s.insertRule('b{color:rgb(5,5,5)',3);
                 return c('b')",
                "rgb(5, 5, 5)",
            ),
            (
                "document.styleSheets[1].insertRule('b{} x',0)",
                "SyntaxError",
            ),
            (
                "document.styleSheets[1].insertRule('b{} i{}',0)",
                "SyntaxError",
            ),
            ("document.styleSheets[1].insertRule('',0)", "SyntaxError"),
            (
                "document.styleSheets[1].insertRule('} i{}',0)",
                "SyntaxError",
            ),
        ],
    );
}

#[test]
fn a_constructed_sheet_takes_thousands_of_rules() {
    check(
        "<u class=k5>u</u>",
        &[
            (
                "const s=new CSSStyleSheet;document.adoptedStyleSheets=[s];
                 for(let i=0;i<1200;i++)s.insertRule(`.k${i}{left:${i}px}`,0);
                 return s.cssRules.length+c('u','left')",
                "12005px",
            ),
            (
                "const s=document.adoptedStyleSheets[0];s.disabled=true;const a=c('u','left');
                 s.disabled=false;return a+c('u','left')",
                "auto5px",
            ),
        ],
    );
}

/// A policy allows the element by its nonce; what a script then puts in the sheet is not checked.
#[test]
fn the_policy_is_about_the_element_and_not_the_rules_of_scripts() {
    let html = "<!DOCTYPE html><meta http-equiv=Content-Security-Policy
        content=\"style-src 'nonce-a'\"><style nonce=a>u{left:1px}</style><u>u</u><script>
        const s=document.querySelector('style').sheet,u=document.querySelector('u');
        s.insertRule('u{color:rgb(1,2,3)}',1);
        console.log(getComputedStyle(u).left+getComputedStyle(u).color)</script>";
    assert_eq!(said(html), ["1pxrgb(1, 2, 3)"]);
}

#[test]
fn cssom_text_is_a_view_of_the_rule_and_reading_it_does_not_change_the_sheet() {
    check(
        "<style>p,b{color:#369;--gap: 9px;margin-left:var(--gap)}</style><p>one</p><b>two</b>",
        &[
            (
                "const r=$('style').sheet.cssRules[0];return r.cssText",
                "p, b { color: rgb(51, 102, 153); --gap: 9px; margin-left: var(--gap); }",
            ),
            (
                "const r=$('style').sheet.cssRules[0];void r.style;return c('p')+' '+c('p','marginLeft')",
                "rgb(51, 102, 153) 9px",
            ),
            (
                "const r=$('style').sheet.cssRules[0];r.selectorText='p';return c('p')+' '+c('b')",
                "rgb(51, 102, 153) rgb(0, 0, 0)",
            ),
            (
                "const r=$('style').sheet.cssRules[0];r.style='margin: 0;color:green';return r.cssText+' '+c('p')",
                "p { margin: 0px; color: green; } rgb(0, 128, 0)",
            ),
            (
                "return $('style').textContent",
                "p,b{color:#369;--gap: 9px;margin-left:var(--gap)}",
            ),
        ],
    );
}

#[test]
fn cssom_namespaces_select_the_same_elements_as_the_cascade() {
    check(
        "<style>@namespace n 'http://www.w3.org/1999/xhtml'; @namespace n 'http://www.w3.org/2000/svg';</style><p>one</p>",
        &[
            (
                "const s=$('style').sheet;s.insertRule('n|p{color:red}',2);return c('p')",
                "rgb(0, 0, 0)",
            ),
            (
                "const s=$('style').sheet;s.deleteRule(2);s.deleteRule(1);s.insertRule('n|p{color:red}',1);return c('p')",
                "rgb(255, 0, 0)",
            ),
            (
                "const s=$('style').sheet;s.cssRules[1].selectorText='unknown|p';return s.cssRules[1].selectorText+' '+c('p')",
                "n|p rgb(255, 0, 0)",
            ),
            (
                "const s=$('style').sheet;s.cssRules[1].selectorText='n|b';return c('p')",
                "rgb(0, 0, 0)",
            ),
        ],
    );
}

#[test]
fn cssom_media_list_writes_restyle_the_original_sheet() {
    check(
        "<style>@media print {p{color:red}}</style><p>one</p>",
        &[
            ("return c('p')", "rgb(0, 0, 0)"),
            (
                "const r=$('style').sheet.cssRules[0];r.media.appendMedium('SCREEN');return c('p')",
                "rgb(255, 0, 0)",
            ),
            (
                "const r=$('style').sheet.cssRules[0];r.media.deleteMedium('screen');return c('p')",
                "rgb(0, 0, 0)",
            ),
            (
                "const r=$('style').sheet.cssRules[0];r.media='(min-width: 200px)';return c('p')",
                "rgb(255, 0, 0)",
            ),
            (
                "const r=$('style').sheet.cssRules[0];r.media='bad$';return r.conditionText+' '+c('p')",
                "not all rgb(0, 0, 0)",
            ),
        ],
    );
}

#[test]
fn cssom_counter_symbols_change_generated_content_on_the_next_layout() {
    check(
        "<style>@counter-style steps{system:cyclic;symbols:'x'} \
         p{display:inline-block;counter-reset:n 1}p::before{content:counter(n,steps)}</style><p></p>",
        &[
            (
                "const p=$('p'),r=$('style').sheet.cssRules[0];const before=p.offsetWidth;\
                 r.symbols='\"xxxxxxxx\"';return before>0&&p.offsetWidth>4*before",
                "true",
            ),
            (
                "const p=$('p'),r=$('style').sheet.cssRules[0];const before=p.offsetWidth;\
                 r.name='other';return p.offsetWidth<before",
                "true",
            ),
        ],
    );
}

#[test]
fn replacing_a_constructed_sheet_keeps_the_live_list_and_restyles_its_host() {
    assert_eq!(
        said(
            r#"<!doctype html><span>Should be green</span><script>
            (async () => {
                const sheet=new CSSStyleSheet(),rules=sheet.cssRules;
                sheet.replaceSync("span{color:blue}");
                const old=rules[0];
                console.log(String(rules===sheet.cssRules));
                const result=await sheet.replace("span{color:lime}");
                console.log(String(result===sheet && rules===sheet.cssRules));
                document.adoptedStyleSheets=[sheet];
                old.style.color="red";
                console.log(getComputedStyle(document.querySelector("span")).color);
            })().catch(e=>console.log(e.name))
        </script>"#
        ),
        ["true", "true", "rgb(0, 255, 0)"]
    );
}
