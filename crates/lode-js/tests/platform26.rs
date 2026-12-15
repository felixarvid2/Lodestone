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
#[test]
fn custom_control_participates_in_validation_and_reset() {
    check(
        r#"
 let log=[];class Field extends HTMLElement{
 static formAssociated=true;
 constructor(){super();this.i=this.attachInternals()}
 formAssociatedCallback(f){log.push(f.localName)}
 formDisabledCallback(v){log.push(String(v))}
 formResetCallback(){log.push('reset')}
 }
 customElements.define("x-field",Field);m.innerHTML="<form><label for=q>Quantity</label><x-field id=q name=amt></x-field></form>";
 const f=m.firstChild,x=f.querySelector("x-field"),i=x.i;
 ok(i.form===f&&f.elements[0]===x&&i.labels[0]===f.firstChild,"owner and labels");
 i.setFormValue("10","ten");i.states.add("chosen");ok(x.matches(":state(chosen)"),"state");
 i.setValidity({customError:true},"invalid");ok(!f.checkValidity()&&i.validationMessage==="invalid","invalid");
 i.setValidity({});x.setAttribute("disabled","");x.removeAttribute("disabled");f.reset();
 ok(i.willValidate&&i.checkValidity()&&log.join()==="form,true,false,reset","callbacks "+log.join());
"#,
    );
}
#[test]
fn calendar_units_step_base_and_sanitization() {
    check(
        r###"
 const t=d.createElement("input");m.append(t);
 t.type="date";t.value="2023-02-29";ok(!t.value&&t.valueAsDate===null&&Number.isNaN(t.valueAsNumber),"invalid date");
 t.value="2024-02-29";ok(t.valueAsNumber===Date.UTC(2024,1,29),"leap day");t.stepUp();ok(t.value==="2024-03-01","date step");
 t.type="week";t.value="2021-W53";ok(!t.value,"week");t.value="2020-W53";
 t.stepUp();ok(t.value==="2021-W01"&&t.valueAsDate.getUTCDay()===1,"ISO year");
 t.type="month";t.value="1969-12";ok(t.valueAsNumber===-1,"month");t.valueAsDate=new Date(0);ok(t.value==="1970-01","month date");
 t.type="time";t.value="23:59:60";ok(!t.value,"seconds");t.value="01:02:03.400";
 ok(t.valueAsNumber===3723400&&t.validity.stepMismatch,"fraction "+t.value);t.step="0.1";t.stepDown();ok(t.value==="01:02:03.3","fraction step");
 t.type="datetime-local";t.value="1970-01-01 02:00:00";ok(t.valueAsNumber===7200000&&t.value==="1970-01-01T02:00"&&t.valueAsDate===null,"datetime");
 throws("InvalidStateError",()=>t.valueAsDate=new Date());t.min="1971-01-01T00:00";ok(t.validity.rangeUnderflow,"min");
 t.type="number";t.min="0.1";t.max="0.9";t.step=".2";t.value="0.4";ok(t.validity.stepMismatch,"base");
 t.stepDown();ok(t.value==="0.3","snap "+t.value);t.valueAsNumber=1;ok(t.validity.rangeOverflow,"max");
 t.value="+1";ok(!t.value,"strict number");t.step="any";throws("InvalidStateError",()=>t.stepUp());
 t.type="range";t.min="0";t.max="10";t.step="2";t.value="7";ok(t.valueAsNumber===8,"range");
 t.type="color";t.value="#ABCDEF";ok(t.value==="#abcdef","color");t.value="red";ok(t.value==="#000000","invalid color");
"###,
    );
}
#[test]
fn hyperlinks_have_live_components_and_a_separate_rel_list() {
    check(
        r###"
 for(const tag of ["a","area"]){
 const el=d.createElement(tag);el.href="https://u:p@one.test:444/old?q=2#z";
 ok(el.origin==="https://one.test:444"&&el.username==="u"&&el.password==="p"&&el.protocol==="https:","credentials");
 el.hostname="two.test";el.port="443";el.pathname="new page";el.search="?q=3";el.hash="end";
 ok(String(el)==="https://u:p@two.test/new%20page?q=3#end",String(el));
 el.rel="next";const list=el.relList;list.add("external");el.className="x";
 el.ping="/ping";el.download="out";el.text="next";
 ok(list===el.relList&&el.rel==="next external"&&el.classList[0]==="x"&&el.getAttribute("ping")==="/ping"&&el.textContent==="next","reflection");
 }
"###,
    );
}
#[test]
fn inert_parsing_and_xml_serialization_of_html() {
    check(
        r###"
 const inert=Document.parseHTMLUnsafe("<!doctype html><body><script>window.parsed=true</script><br><span>&nbsp;</span>");
 ok(!globalThis.parsed&&inert.contentType==="text/html","inert");
 const xml=new XMLSerializer().serializeToString(inert);
 ok(xml.includes('<html xmlns="http://www.w3.org/1999/xhtml">')&&xml.includes("<br />")&&xml.includes("&#160;"),xml);
 const table=d.createElement("table");table.setHTMLUnsafe("<tr><td>cell</td></tr>");
 ok(table.getHTML()==="<tbody><tr><td>cell</td></tr></tbody>",table.getHTML());
 throws("QuotaExceededError",()=>table.setHTMLUnsafe("x".repeat(16385)));
 const svg=new DOMParser().parseFromString('<svg xmlns="http://www.w3.org/2000/svg"><rect/></svg>',"image/svg+xml");
 svg.title="Logo";ok(svg.title==="Logo"&&svg.documentElement.firstChild.localName==="title","svg title "+svg.title);
 svg.title="next";ok(svg.title==="next","replace title");
"###,
    );
}
