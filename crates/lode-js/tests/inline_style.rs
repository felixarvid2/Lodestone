use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};

fn check(src: &'static str, expected: &'static str) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let d =
                lode_html::parse_document("<p style='color:red;margin-top:3px !important'></p>")
                    .document;
            let mut js = JsContext::new(Limits::default());
            js.attach_document(Rc::new(RefCell::new(d))).unwrap();
            js.eval("const p=document.querySelector('p'),s=p.style,out=[]")
                .unwrap();
            js.eval(src).unwrap();
            assert_eq!(js.eval("out.join('|')"), Ok(Value::String(expected.into())));
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn live_cssom_and_direct_changes() {
    check(
        r#"
        out.push(s===p.style,s instanceof CSSStyleDeclaration,s.cssText,s.marginTop,s['margin-top'],
            s.getPropertyValue('COLOR'),s.getPropertyPriority('margin-top'),s.length,s.item(0),s[1],[...s].join());
        s.marginTop='8px';s['background-color']='blue';out.push(p.getAttribute('style'),s.getPropertyPriority('margin-top'));
        p.setAttribute('style','float:right; --Name: Test; width:12px');out.push(s.cssFloat,s.getPropertyValue('--Name'),s.getPropertyValue('--name'));
        p.removeAttribute('style');out.push(s.length,s.color);
    "#,
        "true|true|color: red; margin-top: 3px !important;|3px|3px|red|important|2|color|margin-top|color,margin-top|color: red; margin-top: 8px; background-color: blue;||right|Test||0|",
    );
}

#[test]
fn invalid_declarations_and_extra_properties_do_not_write() {
    check(
        r#"
        const mo=new MutationObserver(()=>{});mo.observe(p,{attributeFilter:['style']});
        s.color='what';s.width='1px; color: blue';s.width='2px !important';s.setProperty('top','4px','normal');s.unknown='red';
        out.push(mo.takeRecords().length,s.color,s.width);
        s.setProperty('background-color','blue','IMPORTANT');
        out.push(s.getPropertyPriority('background-color'),s.removeProperty('BACKGROUND-COLOR'),s.removeProperty('background-color'),mo.takeRecords().length);
        s.color=null;out.push(s.cssText);
    "#,
        "0|red||important|blue||2|margin-top: 3px !important;",
    );
}

#[test]
fn css_text_custom_values_and_reentrant_conversion() {
    check(
        r#"
        s.cssText='color: red; --a: "one;two"; width: bad; color: blue; display: block';
        out.push(s.cssText,s.getPropertyValue('--a'));
        s.setProperty('--Theme','var(--a, green)');
        s.padding={toString(){p.style='color: green';return '1px 2px'}};
        out.push(s.cssText);
        s.cssText='';out.push(s.length,p.hasAttribute('style'));
    "#,
        r#"color: blue; --a: "one;two"; display: block;|"one;two"|color: green; padding: 1px 2px;|0|true"#,
    );
}

/// Script empties a shorthand to undo what it set by longhands, and the other way round. The
/// texts are those of Chromium.
#[test]
fn a_shorthand_covers_its_longhands() {
    check(
        r#"
        s.cssText='';s.marginLeft='1px';s.marginRight='0px';s.margin='';out.push('['+s.cssText+']');
        s.backgroundColor='red';s.background='';out.push('['+s.cssText+']');
        s.border='1px solid red';out.push(s.borderLeftWidth,s.borderColor,s.borderTop);
        s.borderWidth='';out.push(s.borderTopWidth+'.'+s.borderTopStyle);
        s.cssText='margin: 0; margin-left: 1px';s.margin='5px';out.push(s.marginLeft,s.cssText);
        s.marginLeft='';out.push(s.margin+'.'+s.marginTop,s.length);
        s.marginTop=undefined;s.setProperty('margin-top',undefined);out.push(s.marginTop);
        s.marginTop=null;out.push('['+s.marginTop+']');
    "#,
        "[]|[]|1px|red|1px solid red|.solid|5px|margin: 5px;|.5px|3|5px|[]",
    );
}
