//! How many custom elements a page can have, and how deep they make each other.
use lode_js::{EventLoop, Limits, LoopLimits, Value};
use std::{cell::RefCell, rc::Rc};

/// What `src` returns, on the stack of a renderer.
fn answer(src: &'static str) -> String {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let document = lode_html::parse_document("<!doctype html><body>").document;
            let mut events = EventLoop::new(Limits::default(), LoopLimits::default());
            let c = events.js_mut();
            c.attach_document(Rc::new(RefCell::new(document))).unwrap();
            match c.eval(&format!("String((()=>{{{src}}})())")) {
                Ok(Value::String(s)) => s,
                other => panic!("{other:?}"),
            }
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn a_page_has_as_many_elements_as_it_makes() {
    let made = answer(
        "let n=0;
         customElements.define('x-a',class extends HTMLElement{connectedCallback(){n++}});
         for(let i=0;i<5000;i++){const a=document.createElement('x-a');document.body.append(a);a.remove()}
         document.body.innerHTML='<x-a></x-a>'.repeat(5000);
         return [n,document.querySelectorAll('x-a:defined').length]",
    );
    assert_eq!(made, "10000,5000");
}

#[test]
fn a_page_defines_a_thousand_names() {
    let made = answer(
        "for(let i=0;i<1000;i++)customElements.define('x-'+i,class extends HTMLElement{});
         return document.createElement('x-999') instanceof customElements.get('x-999')",
    );
    assert_eq!(made, "true");
}

#[test]
fn elements_make_each_other_through_many_levels() {
    let made = answer(
        "let deepest=0;
         customElements.define('x-n',class extends HTMLElement{connectedCallback(){
            const n=+this.getAttribute('n');deepest=Math.max(deepest,n);
            if(n<60)this.innerHTML=`<x-n n=${n+1}></x-n>`}});
         document.body.innerHTML='<x-n n=1></x-n>';
         return deepest+' '+document.querySelectorAll('x-n').length",
    );
    assert_eq!(made, "60 60");
}

#[test]
fn endless_nesting_ends_and_the_page_goes_on() {
    let made = answer(
        "customElements.define('x-n',class extends HTMLElement{connectedCallback(){
            this.append(document.createElement('x-n'))}});
         customElements.define('x-c',class extends HTMLElement{constructor(){super();new this.constructor}});
         const told=[];
         try{document.body.append(document.createElement('x-n'))}catch(e){told.push(e.name)}
         try{document.createElement('x-c')}catch(e){told.push(e.name)}
         customElements.define('x-z',class extends HTMLElement{connectedCallback(){this.z=1}});
         document.body.append(document.createElement('x-z'));
         told.push(document.querySelector('x-z').z);
         return told+' '+(document.querySelectorAll('x-n').length>50)",
    );
    assert_eq!(made, "1 true");
}
