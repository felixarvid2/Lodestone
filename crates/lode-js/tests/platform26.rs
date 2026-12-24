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
fn web37_roundrect_ellipses() {
    check(
        r###"
const ctx=d.createElement("canvas").getContext("2d"),p=new Path2D();
p.roundRect(40,0,-40,20,[{x:16,y:8},0,0,0]);
ok(!ctx.isPointInPath(p,39,1)&&ctx.isPointInPath(p,1,1)&&ctx.isPointInPath(p,36,6),"reflected ellipse");
ctx.roundRect(0,0,20,20,new Set([100]));
ok(ctx.isPointInPath(10,10)&&!ctx.isPointInPath(1,1),"fit");
throws("RangeError",()=>p.roundRect(0,0,1,1,{x:-1}));
throws("RangeError",()=>p.roundRect(0,0,1,1,[1,2,3,4,5]));
"###,
    );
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
fn web37_canvas_pattern_repeat() {
    check(
        r###"
const image=d.createElement("canvas"),ctx=d.createElement("canvas").getContext("2d");
let n=0;
ok(ctx.createPattern(image,{toString(){n++;return "repeat-x"}}) instanceof CanvasPattern&&n===1,"conversion");
ok(ctx.createPattern(image,null)&&ctx.createPattern(image,""),"default");
throws("SyntaxError",()=>ctx.createPattern(image,false));
throws("TypeError",()=>ctx.createPattern(image,Symbol()));
throws("TypeError",()=>ctx.createPattern.call({},image,"repeat"));
throws("SyntaxError",()=>ctx.createPattern(image,undefined));
"###,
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
fn web37_matrix_scale_origin() {
    check(
        r###"
let order="";const v=n=>({valueOf(){order+=n;return n}});
const origin=new DOMMatrix();
const s=origin.scale(v(2),v(3),v(4),v(5),v(6),v(7));
ok(order==="234567"&&s.e===-5&&s.f===-12&&s.m43===-21,"scale order");
order="";
throws("TypeError",()=>origin.scaleSelf(1,2,3,v(4),Symbol(),v(6)));
ok(order==="4"&&origin.isIdentity,"atomic conversion");
"###,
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
fn web37_matrix_rotation_input() {
    check(
        r###"
let order="";const v=n=>({valueOf(){order+=n;return n}});
const s=new DOMMatrix();
s.rotate(v(1),v(2),v(3));ok(order==="123","Euler input");
s.rotateFromVectorSelf(v(4),v(5));ok(order==="12345","vector input");
ok(new DOMMatrix().rotateFromVector(-0,-0).isIdentity,"zero vector");
ok(new DOMMatrix().skewX(0,45).isIdentity,"ignore extra arguments");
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
fn web37_quad_rect_init() {
    check(
        r###"
let log="";
const q=DOMQuad.fromRect({get height(){log+="h";return -2},get width(){log+="w";return -3},
    get x(){log+="x";return 7},get y(){log+="y";return 6}});
ok(log==="hwxy"&&q.p3.x===4&&q.p3.y===4&&q.getBounds().width===3,"rectangle");
ok(DOMQuad.fromRect(null).p1.w===1,"null");
throws("TypeError",()=>DOMQuad.fromRect(1));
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
 throws("QuotaExceededError",()=>table.setHTMLUnsafe("x".repeat(1024).repeat(1024)+"x"));
 const svg=new DOMParser().parseFromString('<svg xmlns="http://www.w3.org/2000/svg"><rect/></svg>',"image/svg+xml");
 svg.title="Logo";ok(svg.title==="Logo"&&svg.documentElement.firstChild.localName==="title","svg title "+svg.title);
 svg.title="next";ok(svg.title==="next","replace title");
"###,
    );
}
#[test]
fn web37_input_image_reflection() {
    check(
        r###"
const button=d.createElement("input");button.type="image";
ok(button.alt===""&&button.src==="","defaults");
button.alt="Send";button.src="https://example.org/a/../b";
ok(button.getAttribute("alt")==="Send"&&button.getAttribute("src")==="https://example.org/a/../b","attributes");
ok(button.src==="https://example.org/b","resolved");
button.setAttribute("alt","Next");button.removeAttribute("src");
ok(button.alt==="Next"&&button.src==="","live");
throws("TypeError",()=>{button.src=Symbol()});
throws("TypeError",()=>Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"src").get.call(a));
"###,
    );
}

#[test]
fn byte_stream_controller_and_readers() {
    check(
        r###"
 let held;const stream=new ReadableStream({type:"bytes",pull(c){
    const r=c.byobRequest;held=r;
    ok(r instanceof ReadableStreamBYOBRequest&&c instanceof ReadableByteStreamController,"request");
    r.view[0]=10;r.view[1]=20;r.respond(2);c.close();
 }});
 const reader=stream.getReader({mode:"byob"}),v=new Uint16Array(3);
 const chunk=await reader.read(v);
 ok(chunk.value instanceof Uint16Array&&chunk.value.length===1&&v.buffer.byteLength===0,"transfer read");
 ok(held.view===null&&(await reader.read(new Uint8Array(2))).done,"eof");
 reader.releaseLock();
 const auto=new ReadableStream({type:"bytes",autoAllocateChunkSize:8,pull(c){
   const r=c.byobRequest;r.view[0]=23;r.respondWithNewView(r.view.subarray(0,1));c.close()
 }});
 ok((await auto.getReader().read()).value[0]===23,"auto allocation");
"###,
    );
}
#[test]
fn web37_form_autocomplete() {
    check(
        r###"
const form=d.createElement("form");
ok(form.autocomplete==="on"&&form.acceptCharset==="","defaults");
form.autocomplete="OfF";form.acceptCharset="UTF-8";
ok(form.getAttribute("autocomplete")==="OfF"&&form.autocomplete==="off","keyword");
ok(form.getAttribute("accept-charset")==="UTF-8","charset");
form.setAttribute("autocomplete","custom");ok(form.autocomplete==="on","invalid");
throws("TypeError",()=>Object.getOwnPropertyDescriptor(HTMLFormElement.prototype,"autocomplete").get.call(a));
"###,
    );
}

#[test]
fn byte_streams_fill_views_clone_branches_and_limit_slow_consumers() {
    check(
        r###"
 const source=new ReadableStream({type:"bytes",start(c){c.enqueue(Uint8Array.of(1,2,3,4,5));c.close()}});
 const [one,two]=source.tee(),first=one.getReader({mode:"byob"}),second=two.getReader();
 const val=(await first.read(new Uint8Array(2))).value;
 val[0]=10;ok((await second.read()).value.join()==="1,2,3,4,5","independent");
 const buf=new ArrayBuffer(16),tail=await first.read(new DataView(buf,4,3));
 ok(tail.value.getUint8(0)===3&&tail.value.byteOffset===4&&tail.value.byteLength===3,"offset");
 let i=0;
 const split=new ReadableStream({type:"bytes",pull(c){
    const req=c.byobRequest;req.view[0]=++i;req.respond(1);if(i===3)c.close();
 }});
 const reader=split.getReader({mode:"byob"});
 ok((await reader.read(new Uint8Array(4),{min:3})).value.join()==="1,2,3","minimum");
 throws("QuotaExceededError",()=>new ReadableStream({type:"bytes",autoAllocateChunkSize:2097153}));
 const big=new ReadableStream({type:"bytes",pull(c){c.enqueue(new Uint8Array(1048576))}});
 const [fast,slow]=big.tee(),r=fast.getReader();
 await r.read();await r.read();await r.read();
 try{await r.read();throw Error("unbounded")}catch(e){ok(e.name==="QuotaExceededError","slow branch "+e.name)}
 try{await slow.getReader().read();throw Error("unbounded slow")}catch(e){ok(e.name==="QuotaExceededError","slow")}
"###,
    );
}
#[test]
fn web37_html_translation() {
    check(
        r###"
ok(a.translate,"default");m.setAttribute("translate","NO");
a.setAttribute("translate","invalid");ok(!a.translate,"inherit");
a.translate=true;ok(a.translate&&a.getAttribute("translate")==="yes","override");
a.removeAttribute("translate");Object.defineProperty(a,"parentElement",{value:null});
ok(!a.translate,"private parent");
d.body.append(a);ok(a.translate,"reparent");
m.translate=false;ok(m.getAttribute("translate")==="no","write");
"###,
    );
}

#[test]
fn stream_from_async_iteration_pipe_options_and_cancellation() {
    check(
        r###"
 let stopped=false;const it={i:0,next(){return {done:false,value:++this.i}},return(){stopped=true;return {done:true}},[Symbol.iterator](){return this}};
 const src=ReadableStream.from(it);
 for await(const n of src.values({preventCancel:true})){ok(n===1,"one");break}
 ok(!stopped&&!src.locked,"released");
 for await(const n of src){ok(n===2,"two");break}ok(stopped,"canceled");
 let done=false,values="";
 const sink=new WritableStream({write(n){values+=n},close(){done=true}});
 await ReadableStream.from([Promise.resolve(1),2]).pipeTo(sink,{preventClose:true});
 ok(!done&&values==="12"&&!sink.locked,"preventClose");await sink.close();
 const ac=new AbortController();let canceled=false,aborted=false;
 const s=new ReadableStream({cancel(){canceled=true}}),w=new WritableStream({abort(){aborted=true}});
 const job=s.pipeTo(w,{signal:ac.signal,preventCancel:true,preventAbort:true});ac.abort("reason");
 try{await job;throw Error("ignored")}catch(e){ok(e==="reason","reason")}
 ok(!aborted&&!canceled&&!s.locked&&!w.locked,"abort flags");
"###,
    );
}
#[test]
fn web37_table_presentation() {
    check(
        r###"
const table=d.createElement("table"),body=table.createTBody(),row=body.insertRow(),cell=row.insertCell();
for(const el of [table,body,row,cell]){
    el.align="right";ok(el.getAttribute("align")==="right","align");
    if(el!==table){el.setAttribute("valign","top");ok(el.vAlign==="top","vertical")}
}
table.cellPadding=3;table.cellSpacing=null;cell.bgColor=null;
ok(table.getAttribute("cellpadding")==="3"&&table.getAttribute("cellspacing")===""&&cell.getAttribute("bgcolor")==="","legacy null");
throws("TypeError",()=>Object.getOwnPropertyDescriptor(HTMLTableRowElement.prototype,"align").get.call(cell));
"###,
    );
}

#[test]
fn encoding_streams_keep_boundary_state_and_reject_bad_bytes() {
    check(
        r###"
 const chars=ReadableStream.from(["\ud83d","\ude03","!"]).pipeThrough(new TextEncoderStream());
 let result="";for await(const s of chars.pipeThrough(new TextDecoderStream("utf-8",{fatal:true})))result+=s;
 ok(result==="😃!","surrogate split");
 const decode=new TextDecoderStream("csShiftJIS",{ignoreBOM:true});
 ok(decode.encoding==="shift_jis"&&decode.ignoreBOM,"decoder label");
 const data=ReadableStream.from([Uint8Array.of(0x82),Uint8Array.of(0xa0)]).pipeThrough(decode);
 ok((await data.getReader().read()).value==="あ","multibyte");
 const fatal=ReadableStream.from([Uint8Array.of(0xc3)]).pipeThrough(new TextDecoderStream("utf-8",{fatal:true}));
 try{await fatal.getReader().read();throw Error("expected error")}catch(e){ok(e.name==="TypeError",e.name)}
 const byLabel=[["utf-16","utf-16le"],["unicodefffe","utf-16be"],["csiso2022jp","iso-2022-jp"],["windows-31j","shift_jis"],["gb2312","gbk"],["latin1","windows-1252"],["x-user-defined","x-user-defined"]];
 for(const [label,name] of byLabel)ok(new TextDecoder(label).encoding===name,label);
 const out=Uint8Array.of(42,42,42);let status=new TextEncoder().encodeInto("😀",out);
 ok(!status.read&&!status.written&&out[0]===42,"partial scalar");
 throws("RangeError",()=>new TextDecoder().decode(new Uint8Array(16777217)));
"###,
    );
}
#[test]
fn web37_meter_ranges() {
    check(
        r###"
const g=d.createElement("meter");
ok(g.min===0&&g.max===1&&g.low===0&&g.high===1&&g.optimum===0.5&&g.value===0,"defaults");
g.min=4;g.max=10;g.low=9;g.high=2;g.value=15;
ok(g.high===9&&g.value===10&&g.optimum===7&&g.getAttribute("value")==="15","bounds");
g.setAttribute("min","2e1");ok(g.max===20&&g.low===20&&g.optimum===20,"reversed");
throws("TypeError",()=>{g.value=Infinity});
ok(g.getAttribute("value")==="15","unchanged");
"###,
    );
}

#[test]
fn custom_control_budgets_use_internal_file_metadata() {
    check(
        r###"
 class Box extends HTMLElement{
    static formAssociated=true;
    constructor(){super();this.internals=this.attachInternals()}
 }
 const iter=Array.prototype[Symbol.iterator];
 try {
   Array.prototype[Symbol.iterator]=function(){throw Error("private array")};
   customElements.define("test-box",Box);
 } finally {Array.prototype[Symbol.iterator]=iter}
 const file=new File([new Uint8Array(8388608)],"document");
 Object.defineProperty(file,"size",{value:0});
 for(let i=0;i<3;i++)new Box().internals.setFormValue(file);
 throws("QuotaExceededError",()=>new Box().internals.setFormValue(file));
"###,
    );
}
#[test]
fn web37_progress_html_numbers() {
    check(
        r###"
const bar=d.createElement("progress");
ok(bar.position===-1,"indeterminate");
bar.setAttribute("max"," 2e1 items");bar.setAttribute("value","5.0done");
ok(bar.max===20&&bar.value===5&&bar.position===0.25,"decimal prefix");
bar.setAttribute("value","0x10");ok(bar.value===0,"not hexadecimal");
bar.setAttribute("value","1e9999");ok(bar.position===0,"infinite");
"###,
    );
}

#[test]
fn byte_tee_forwards_buffer_demand_and_counts_queued_bytes() {
    check(
        r###"
 let count=0;
 const source=new ReadableStream({type:"bytes",pull(c){
    const req=c.byobRequest;
    ok(req&&req.view.length===4,"BYOB demand");
    req.view[0]=++count;req.respond(1);
    if(count===2)c.close();
 }});
 const [x,y]=source.tee(),left=x.getReader({mode:"byob"}),right=y.getReader();
 for(let n=1;n<3;n++){
   ok((await left.read(new Uint8Array(4))).value[0]===n,"read");
   ok((await right.read()).value[0]===n,"sibling");
 }
 ok((await right.read()).done,"end");
 let c;
 const s=new ReadableStream({type:"bytes",start(controller){c=controller}}, {highWaterMark:8});
 c.enqueue(new Uint8Array(new ArrayBuffer(512),4,5));
 ok(c.desiredSize===3,"desired size only counts queued bytes");
 const r=s.getReader({mode:"byob"});
 await r.read(new Uint8Array(2));
 ok(c.desiredSize===5,"partial read");
 const old=new ArrayBuffer(2097153);
 Object.setPrototypeOf(old,null);
 throws("QuotaExceededError",()=>new ReadableStream({start(k){k.enqueue(old)}}));
"###,
    );
}

#[test]
fn web37_option_construction() {
    check(
        r###"
throws("TypeError",()=>Option("plain call"));
const o=new Option(null,null,true,false);
ok(o.text==="null"&&o.value==="null"&&o.defaultSelected&&!o.selected,"null strings");
const value=new Option("word",undefined);
ok(!value.hasAttribute("value")&&value.value==="word","omitted value");
throws("TypeError",()=>new Option(Symbol()));
throws("TypeError",()=>new Option("text",Symbol()));
"###,
    );
}

#[test]
fn stream_roles_cannot_be_borrowed_to_release_locks_or_inject_chunks() {
    check(
        r###"
 let rc,sc;
 const data=new ReadableStream({start(c){rc=c}}),reader=data.getReader();
 const sink=new WritableStream({start(c){sc=c}}),writer=sink.getWriter();
 const readers=ReadableStreamDefaultReader.prototype,writers=WritableStreamDefaultWriter.prototype;
 for(const o of [reader,data,writer,sink,sc]){
    throws("TypeError",()=>ReadableStreamDefaultController.prototype.enqueue.call(o,"fake"));
    throws("TypeError",()=>ReadableByteStreamController.prototype.close.call(o));
 }
 throws("TypeError",()=>readers.releaseLock.call(data));
 throws("TypeError",()=>writers.releaseLock.call(sink));
 throws("TypeError",()=>writers.releaseLock.call(reader));
 throws("TypeError",()=>new WritableStreamDefaultWriter(sc));
 throws("TypeError",()=>new ReadableStreamDefaultReader(rc));
 try{await readers.read.call(data);throw Error("read")}catch(e){ok(e.name==="TypeError","brand")}
 try{await writers.write.call(reader,1);throw Error("write")}catch(e){ok(e.name==="TypeError","writer brand")}
 ok(data.locked&&sink.locked,"still locked");
 rc.enqueue("real");rc.close();
 ok((await reader.read()).value==="real"&&(await reader.read()).done,"no forged data");
 await writer.write(1);await writer.close();
 reader.releaseLock();writer.releaseLock();
 reader.releaseLock();writer.releaseLock();
 ok(!data.locked&&!sink.locked,"released");
 "###,
    );
}

#[test]
fn web37_custom_validity_message() {
    check(
        r###"
for(const tag of ["input","textarea"]){
    const c=d.createElement(tag);c.setCustomValidity("old");
    throws("TypeError",()=>c.setCustomValidity());
    throws("TypeError",()=>c.setCustomValidity(Symbol()));
    ok(c.validity.customError&&c.validationMessage==="old","preserved");
    c.setCustomValidity(null);ok(c.validationMessage==="null","string");
    c.setCustomValidity("");ok(c.checkValidity(),"cleared");
}
"###,
    );
}

#[test]
fn pipe_cancellation_uses_private_signal_state_and_releases_both_locks() {
    check(
        r###"
 const ac=new AbortController(),signal=ac.signal;
 let stopped=0,aborted=0,reason={},traps=0;
 const source=new ReadableStream({cancel(e){if(e===reason)stopped++}});
 const sink=new WritableStream({abort(e){if(e===reason)aborted++}});
 signal.addEventListener("abort",e=>e.stopImmediatePropagation());
 for(const k of ["addEventListener","removeEventListener","aborted","reason"])
     Object.defineProperty(signal,k,{get(){traps++;throw Error("hook")}});
 const pipe=source.pipeTo(sink,{signal});
 signal.dispatchEvent(new Event("abort"));await 0;
 ok(!stopped&&!aborted&&source.locked&&sink.locked,"synthetic");
 ac.abort(reason);
 try{await pipe;throw Error("fulfilled")}catch(e){ok(e===reason,"private reason")}
 ok(!traps&&!source.locked&&!sink.locked&&stopped===1&&aborted===1,"released");
 const fake=Object.create(AbortSignal.prototype),r=new ReadableStream(),w=new WritableStream();
 try{await r.pipeTo(w,{signal:fake});throw Error("accepted")}catch(e){ok(e.name==="TypeError","signal")}
 ok(!r.locked&&!w.locked,"invalid signal");
 const second=new AbortController();second.abort(7);
 try{await r.pipeTo(w,{signal:second.signal,preventAbort:true,preventCancel:true})}
 catch(e){ok(e===7,"pre-aborted")}
 ok(!r.locked&&!w.locked,"pre-abort released");
 "###,
    );
}

#[test]
fn web37_media_attribute_dimensions() {
    check(
        r###"
for(const tag of ["video","source"]){
    const el=d.createElement(tag);
    ok(el.width===0&&el.height===0,"defaults");
    el.width=80.9;el.setAttribute("height"," +64px");
    ok(el.getAttribute("width")==="80"&&el.height===64,"dimensions");
    el.setAttribute("width","-2");ok(el.width===0,"negative");
    if(tag==="video")ok(el.videoHeight===0,"intrinsic");
}
"###,
    );
}

#[test]
fn builtin_transforms_use_original_controllers_and_private_readers() {
    check(
        r###"
 let traps=0;
 function replaced(){traps++;throw Error("page hook")}
 const read=ReadableStreamDefaultReader.prototype.read;
 for(const proto of [ReadableStreamDefaultController.prototype,ReadableByteStreamController.prototype,
                     TransformStreamDefaultController.prototype,WritableStreamDefaultController.prototype]){
    for(const k of ["enqueue","close","error"])proto[k]=replaced;
    Object.defineProperty(proto,"desiredSize",{get:replaced});
 }
 for(const k of ["read","releaseLock","cancel"])ReadableStreamDefaultReader.prototype[k]=replaced;
 for(const k of ["write","releaseLock","close","abort"])WritableStreamDefaultWriter.prototype[k]=replaced;
 for(const C of [CompressionStream,DecompressionStream,TextDecoderStream,TextEncoderStream])
     Object.setPrototypeOf(C,replaced);
 const left=ReadableStream.from(["abc","def"]).tee();
 const roundtrip=left[0].pipeThrough(new TextEncoderStream()).pipeThrough(new CompressionStream("gzip"))
     .pipeThrough(new DecompressionStream("gzip")).pipeThrough(new TextDecoderStream());
 let out="",other="",bytes=0;
 await roundtrip.pipeTo(new WritableStream({write(v){out+=v}}));
 for await(const c of left[1])other+=c;
 const reader=new Blob(["a"]).stream().getReader();
 bytes=(await read.call(reader)).value[0];
 ok(out==="abcdef"&&other===out&&bytes===97&&!traps,"original controllers");
 "###,
    );
}

#[test]
fn web37_stream_reader_mode() {
    check(
        r###"
let reads=0;
const opts={get mode(){reads++;return {toString(){reads++;return "byob"}}}};
const s=new ReadableStream({type:"bytes"});
throws("TypeError",()=>s.getReader.call({},opts));
ok(!reads,"brand first");
throws("TypeError",()=>s.getReader(5));ok(!s.locked,"not locked");
const r=s.getReader(opts);
ok(r instanceof ReadableStreamBYOBReader&&reads===2&&s.locked,"converted");
r.releaseLock();ok(s.getReader(null) instanceof ReadableStreamDefaultReader,"null options");
"###,
    );
}

#[test]
fn stream_callbacks_keep_their_own_promises_and_public_jobs_cannot_reorder_writes() {
    check(
        r###"
 const frozen=Object.freeze(Promise.resolve("ok"));
 const transform=new TransformStream({
    start(){return frozen},
    transform(v,c){c.enqueue(v+1);return frozen},
    flush(){return frozen}
 });
 let order="";
 const dst=new WritableStream({
    start(){return frozen},
    write(x){order+=x;return frozen},
    close(){return frozen}
 });
 const src=new ReadableStream({start(c){c.enqueue(1);c.close();return frozen}});
 await src.pipeThrough(transform).pipeTo(dst);
 ok(order==="2"&&!Object.hasOwn(frozen,"constructor"),"caller promises");
 let release;
 const pause=new Promise(resolve=>{release=resolve});
 const writer=new WritableStream({write(v){order+=v;return v===1?pause:frozen}}).getWriter();
 const job=writer.write(1);
 ok(!Object.hasOwn(job,"constructor"),"public write");
 Object.defineProperty(job,"constructor",{get(){throw Error("internal dependency")}});
 const second=writer.write(3);
 await 0;await 0;await 0;
 ok(!order.includes("3"),"order before release");
 release();await second;await writer.close();
 ok(order==="213","writes in order");
 "###,
    );
}

#[test]
fn element_internals_validity_and_states_have_distinct_receivers() {
    check(
        r#"
        class Field extends HTMLElement{
            static formAssociated=true;
            constructor(){super();this.i=this.attachInternals()}
        }
        customElements.define("x-checked",Field);
        const el=new Field(), i=el.i, v=i.validity, s=i.states;
        throws("TypeError",()=>ElementInternals.prototype.setFormValue.call(v,"forged"));
        throws("TypeError",()=>ElementInternals.prototype.setValidity.call(s,{customError:true},"forged"));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(ValidityState.prototype,"valid").get.call(i));
        throws("TypeError",()=>CustomStateSet.prototype.add.call(i,"forged"));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(ElementInternals.prototype,"role").get.call(v));
        ok(!el.matches(":state(forged)") && v.valid,"no mutation on wrong receiver");
        const outside=d.createElement("b");
        el.contains=()=>true;
        throws("NotFoundError",()=>i.setValidity({customError:true},"error",outside));
        ok(v.valid,"invalid anchor kept previous state");
    "#,
    );
}

#[test]
fn custom_states_ignore_a_replaced_parent_iterator_and_set_methods() {
    check(
        r#"
        class Field extends HTMLElement {
            constructor(){super();this.i=this.attachInternals()}
        }
        customElements.define("x-states",Field);
        let leaks=0;
        Object.setPrototypeOf(CustomStateSet,class extends Set {constructor(){super();leaks++}});
        const el=new Field(), states=el.i.states;
        ok(leaks===0 && states instanceof CustomStateSet,"custom state constructor");
        throws("TypeError",()=>Set.prototype.add.call(states,"untracked"));
        states.add(42).add("on").add("on");
        const seen=[];
        states.forEach((v,k,target)=>{if(target===states&&k===v)seen.push(v)});
        ok(states.has("42")&&states.size===2&&seen.join()==="42,on","private setlike");
        ok([...states].join()===[...states.keys()].join()&&[...states.entries()][0][0]==="42","iteration");
        states.clear();
        const trap=()=>{throw Error("replaced operation")};
        Object.setPrototypeOf(CustomStateSet.prototype,{add:trap,delete:trap});
        states[Symbol.iterator]=trap;
        const methods=CustomStateSet.prototype;
        methods.add.call(states,"on");methods.add.call(states,"busy");
        ok(el.matches(":state(on):state(busy)"),"added");
        ok(methods.delete.call(states,"on")&&!el.matches(":state(on)"),"deleted");
        states.delete=trap;
        methods.clear.call(states);
        ok(!el.matches(":state(busy)"),"cleared");
    "#,
    );
}

#[test]
fn custom_state_set_matches_native_limits_and_recovers_after_clear() {
    check(
        r#"
        class Item extends HTMLElement {constructor(){super();this.i=this.attachInternals()}}
        customElements.define("x-item",Item);
        const el=new Item(), s=el.i.states;
        for(let i=0;i<64;i++)s.add("s"+i);
        throws("QuotaExceededError",()=>s.add("extra"));
        throws("QuotaExceededError",()=>s.add("é".repeat(65)));
        s.add("s63");
        ok(s.size===64&&!el.matches(":state(extra)")&&el.matches(":state(s63)"),"quota is atomic");
        s.clear();
        s.add("next");
        ok(s.size===1&&el.matches(":state(next)")&&!el.matches(":state(s63)"),"capacity returned");
    "#,
    );
}
