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

#[test]
fn customized_builtins_are_defined_created_and_cloned() {
    let made = answer(
        "class XButton extends HTMLButtonElement {
            constructor(){super();this.made=true}
         }
         customElements.define('x-button',XButton,{extends:'button'});
         const b=document.createElement('button',{is:'x-button'});
         const plain=document.createElement('button','x-button');
         const c=b.cloneNode();
         document.body.append(b);
         return [b instanceof XButton,b instanceof HTMLButtonElement,b.localName,
                 b.hasAttribute('is'),b.outerHTML,b.made,plain instanceof XButton,
                 c instanceof XButton,c.hasAttribute('is'),c.outerHTML].join('|')",
    );
    assert_eq!(
        made,
        "true|true|button|false|<button is=\"x-button\"></button>|true|false|true|false|<button is=\"x-button\"></button>"
    );
}

#[test]
fn customized_builtins_upgrade_from_markup_and_definitions() {
    let made = answer(
        "const before=document.createElement('div',{is:'x-box'});
         document.body.innerHTML='<div is=\"x-box\" id=\"parsed\"></div>';
         class XBox extends HTMLDivElement{}
         const parsed=document.getElementById('parsed');
         const wasDefined=parsed.matches(':defined')+' '+before.matches(':defined');
         customElements.define('x-box',XBox,{extends:'div'});
         const afterDefine=parsed instanceof XBox;
         document.body.append(before);
         return [wasDefined,afterDefine,before instanceof XBox,
                 parsed.matches(':defined'),parsed.outerHTML].join('|')",
    );
    assert_eq!(
        made,
        "false false|true|true|true|<div is=\"x-box\" id=\"parsed\"></div>"
    );
}

#[test]
fn define_validates_the_extends_option() {
    let made = answer(
        "const out=[];
         for(const [name,ext] of [['x-a','x-b'],['x-c','nope'],['x-d','']]){
           try{customElements.define(name,class extends HTMLElement{}, {extends:ext})}
           catch(e){out.push(e.name)}
         }
         customElements.define('x-ok',class extends HTMLDivElement{},{extends:'div'});
         out.push(customElements.get('x-ok')===undefined);
         return out.join(',')",
    );
    assert_eq!(
        made,
        "NotSupportedError,NotSupportedError,NotSupportedError,false"
    );
}

#[test]
fn html_constructor_uses_new_target_prototype() {
    let made = answer(
        "const p1={one:1},p2={two:2};let use=p1;
         function T(){Reflect.construct(HTMLElement,[],new.target)}
         const C=new Proxy(T,{get(t,k){if(k==='prototype')return use;return t[k]}});
         customElements.define('x-dyn',C);
         use=p2;
         const o=new C();
         return [Object.getPrototypeOf(o)===p2,Object.getPrototypeOf(o)===p1].join('|')",
    );
    assert_eq!(made, "true|false");
}

#[test]
fn customized_builtin_attaches_no_internals() {
    let made = answer(
        "class D extends HTMLDivElement{}
         customElements.define('x-div',D,{extends:'div'});
         const d=document.createElement('div',{is:'x-div'});
         class N extends HTMLElement{static get disabledFeatures(){return ['internals']}}
         customElements.define('x-n',N);
         const n=document.createElement('x-n');
         class Y extends HTMLElement{}
         customElements.define('x-y',Y);
         const y=document.createElement('x-y');
         const out=[];
         for(const el of [d,n,y]){
           try{out.push(el.attachInternals() instanceof ElementInternals)}
           catch(e){out.push(e.name)}
         }
         return out.join('|')",
    );
    assert_eq!(made, "NotSupportedError|NotSupportedError|true");
}

#[test]
fn constructor_interface_must_match_the_extended_element() {
    let made = answer(
        "class Bad extends HTMLElement{}
         customElements.define('x-bad',Bad,{extends:'button'});
         let threw='';
         try{new Bad()}catch(e){threw=e.name}
         class Good extends HTMLButtonElement{}
         customElements.define('x-good',Good,{extends:'button'});
         return threw+'|'+(new Good() instanceof Good)+'|'+(new Good() instanceof HTMLButtonElement)",
    );
    assert_eq!(made, "TypeError|true|true");
}
