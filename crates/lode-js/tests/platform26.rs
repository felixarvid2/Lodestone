use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};
fn check(src: &'static str) {
    std::thread::Builder::new().stack_size(128<<20).spawn(move||{
        let d=lode_html::parse_document("<!doctype html><body><main><p id=a>one</p><p id=b>two</p></main>").document;
        let mut c=JsContext::new(Limits::default());
        c.set_secure_context(true);
        c.attach_document(Rc::new(RefCell::new(d))).unwrap();
        let prelude="const d=document, m=d.querySelector('main'),a=m.firstChild,b=m.lastChild; function ok(v,k){if(!v)throw Error(k)} function throws(name,fn){try{fn()}catch(e){if(e.name===name)return;throw e;}throw Error('missing '+name)}";
        let code=format!("{prelude}\nglobalThis.result='pending'; (async()=>{{{src}}})().then(()=>result='ok',e=>result=e.name+' '+e.message);true");
        assert_eq!(c.eval(&code),Ok(Value::Bool(true)));
        assert_eq!(c.eval("result"),Ok(Value::String("ok".into())));
    }).unwrap().join().unwrap();
}
#[test]
fn focus_reflection_and_silent_value_assignments() {
    check(
        r#"
 m.innerHTML='<a href="/">a</a><button></button><input><textarea></textarea><div></div>';
 ok(Array.from(m.children,e=>e.tabIndex).join()==="0,0,0,0,-1","defaults");
 const t=m.querySelector("textarea");let count=0;t.oninput=t.onchange=()=>count++;
 t.focus({preventScroll:true});t.value="one";t.blur();
 ok(!count&&new InputEvent("input").getTargetRanges().length===0,"silent");
 m.setAttribute("inert","");t.focus();ok(d.activeElement!==t,"inert subtree");
"#,
    );
}
