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
fn table_rows_in_sections_are_live() {
    check(
        r#"
 const t=d.createElement('table');m.append(t);
 const rows=t.rows, body=t.createTBody(), mid=t.insertRow(), cells=mid.cells;
 ok(t instanceof HTMLTableElement&&mid instanceof HTMLTableRowElement,'prototypes');
 const c=mid.insertCell();mid.insertCell(0);
 c.rowSpan=0;c.colSpan=9999;c.abbr='name';c.headers='head';c.scope='COL';
 ok(c.cellIndex===1&&c.rowSpan===0&&c.colSpan===1000&&c.scope==='col','cell');
 const end=t.createTFoot().insertRow(),first=t.createTHead().insertRow();
 ok(rows.length===3&&rows[0]===first&&rows[1]===mid&&end.rowIndex===2&&end.sectionRowIndex===0,'rows');
 ok(t.createCaption()===t.caption&&mid.parentElement===body,'caption');
 mid.deleteCell(-1);t.deleteRow(-1);t.deleteTHead();t.deleteTFoot();t.deleteCaption();
 ok(cells.length===1&&rows.length===1&&t.caption===null,'delete');
 throws('IndexSizeError',()=>t.insertRow(2));throws('IndexSizeError',()=>body.deleteRow(-2));
"#,
    );
}
#[test]
fn select_and_option_lists() {
    check(
        r#"
 m.innerHTML='<form><select name=pet><optgroup label=Pets><option id=cat>Cat</option></optgroup></select><datalist></datalist></form>';
 const f=d.forms[0],s=f.pet,l=s.options, selected=s.selectedOptions;
 ok(l instanceof HTMLOptionsCollection&&s[0]===l.cat&&s.namedItem("cat")===s.item(0),"option lookup");
 const o=new Option("Dog","d",true,true);s.add(o,0);
 ok(o.index===0&&o.text==="Dog"&&o.label==="Dog"&&o.form===f&&o.defaultSelected,"new option");
 l.selectedIndex=1;ok(selected.length===1&&selected[0]===l.cat&&s.value==="Cat","select");
 s.multiple=true;s.size=4;l[0]=new Option("Fish");s[3]=new Option("X");
 ok(l.length===4&&l[0].text==="Fish"&&s.size===4&&s[3].index===3,"assign");
 l.remove(1);l.length=1;s.length=2;ok(l.length===2&&s.type==="select-multiple","length");
 throws("QuotaExceededError",()=>l.length=10001);
 const data=d.querySelector("datalist");data.append(o);ok(data.options[0]===o,"datalist");
"#,
    );
}
#[test]
fn form_controls_and_output() {
    check(
        r#"
 const forms=d.forms,anchors=d.anchors;
 m.innerHTML='<form id=f><input name=username><input type=radio name=g value=a checked><input name=g value=b type=radio><output name=result for="a b">first</output><input name=submit></form><embed><a name=x></a>';
 const f=forms[0],controls=f.elements;
 ok(controls instanceof HTMLFormControlsCollection&&f.username===f[0]&&typeof f.submit==="function","controls");
 const radios=controls.namedItem("g");
 ok(radios instanceof RadioNodeList&&radios.value==="a","radios");
 radios.value="b";ok(f.g.value==="b"&&controls.g[1].checked,"value"); f[1].remove();
 ok(radios.length===1&&f.g===radios[0],"live");
 const out=f.result;out.value="next";out.htmlFor.add("c");
 ok(out.defaultValue==="first"&&out.value==="next"&&out.form===f&&out.getAttribute("for")==="a b c","output");
 ok(d.embeds===d.plugins&&anchors[0].getAttribute("name")==="x"&&forms===d.forms,"document");
"#,
    );
}
#[test]
fn no_media_playback() {
    check(
        r#"
 const v=d.createElement("video"),x=new Audio("a.mp3");
 ok(x instanceof HTMLAudioElement&&v instanceof HTMLMediaElement&&x.paused&&v.videoWidth===0&&x.canPlayType("")==="","media");
 v.volume=.5;v.currentTime=12;v.muted=true;v.controls=true;v.crossOrigin="anonymous";
 ok(v.volume===.5&&v.currentTime===12&&v.muted&&!v.defaultMuted&&v.hasAttribute("controls"),"state");
 throws("IndexSizeError",()=>v.volume=2);
 let e;v.onerror=()=>e=v.error;v.load();ok(e instanceof MediaError&&e.code===4,"error");
 ok(await x.play().catch(e=>e.name)==="NotSupportedError","play");
"#,
    );
}
#[test]
fn lock_queue_and_signal_composition() {
    check(
        r#"
 const locks=navigator.locks,log=[];
 let done;
 const a=locks.request("x", {mode:"shared"},l=>new Promise(r=>{log.push(l.mode);done=r}));
 const b=locks.request("x",{mode:"shared"},l=>log.push("shared2"));
 const exclusive=locks.request("x",l=>log.push(l.name));
 const abort=new AbortController();
 const queued=locks.request("x",{signal:abort.signal},()=>{}).catch(e=>e.name);
 const all=AbortSignal.any([abort.signal,new AbortController().signal]);
 abort.abort("stop");ok(all.reason==="stop"&&await queued==="AbortError","abort");
 ok((await locks.query()).pending.length===1,"pending");
 ok(await locks.request("x",{ifAvailable:true},l=>l)===null,"busy");
 done(); await Promise.all([a,b,exclusive]);ok(log.join()==="shared,shared2,x","order");
 const old=locks.request("x",()=>new Promise(()=>{})).catch(e=>e.name);
 await locks.request("x",{steal:true},l=>ok(l instanceof Lock,"steal"));
 ok(await old==="AbortError"&&(await locks.query()).held.length===0,"released");
"#,
    );
}
#[test]
fn storage_and_orientation_without_grants() {
    check(
        r#"
 ok(navigator.languages.join()==="en-US,en"&&navigator.hardwareConcurrency===2,"fixed");
 ok(await navigator.storage.persist()===false&&await navigator.storage.persisted()===false,"persistence");
 ok(await navigator.storage.estimate().catch(e=>e.name)==="SecurityError","unavailable");
 ok(await screen.orientation.lock("landscape").catch(e=>e.name)==="NotSupportedError","rotation");
"#,
    );
}
#[test]
fn matrices_and_points() {
    check(
        r#"
const r=new DOMMatrixReadOnly("translate(10px, 5px) scale(2)");
ok(r.toString()==="matrix(2, 0, 0, 2, 10, 5)",r.toString());
ok(new DOMPoint(3,4).matrixTransform(r).y===13);
ok(r.inverse().transformPoint({x:16}).x===3);
ok(DOMMatrix.fromMatrix(r).multiplySelf(r.inverse()).isIdentity);
const t=new DOMMatrix("rotateX(90deg) translateZ(2px)");
ok(!t.is2D&&Math.abs(t.transformPoint().y+2)<1e-6);
ok(!DOMMatrix.fromFloat64Array(t.toFloat64Array()).is2D);
ok(Number.isNaN(new DOMMatrix().scaleSelf(0).invertSelf().a));
ok(DOMQuad.fromRect({x:2,width:-4}).getBounds().left===-2);
throws("SyntaxError",()=>new DOMMatrix("translate(15%)"));
throws("SyntaxError",()=>new DOMMatrix("translate(1em)"));"#,
    );
}
#[test]
fn offscreen_and_matrix() {
    check(
        r#"
const el=d.createElement("canvas"),o=el.transferControlToOffscreen(),ctx=o.getContext('2d');
ok(ctx.canvas===o&&ctx instanceof OffscreenCanvasRenderingContext2D,"context");
throws("InvalidStateError",()=>el.getContext("2d"));
throws("QuotaExceededError",()=>new OffscreenCanvas(99999,2));
o.width=o.height=4;
ctx.setTransform(new DOMMatrix().translateSelf(1,1));
ok(ctx.getTransform() instanceof DOMMatrix&&ctx.getTransform().e===1);
ctx.fillStyle="red";ctx.fillRect(0,0,1,1);
ok(ctx.getImageData(1,1,1,1).data[0]===255,"pixel");
ok((await o.convertToBlob()).type==="image/png");
const pic=o.transferToImageBitmap();
ok(ctx.getImageData(1,1,1,1).data[3]===0,"clear");
const target=new OffscreenCanvas(4,4).getContext("2d");target.drawImage(pic,0,0);
ok(target.getImageData(1,1,1,1).data[0]===255,"copy");
"#,
    );
}
#[test]
fn grouping_rules_and_supports() {
    check(
        r#"
ok(CSS.supports("display","block")&&CSS.supports("(display: block) and (color: red)"),'supports');
ok(!CSS.supports('nosuch','foo')&&!CSS.supports('(display: something-bogus)'));
ok(CSS.escape("-1x#")==="-\\31 x\\#","escape");
const s=new CSSStyleSheet();s.replaceSync("@layer a,b; @layer a { @supports (display:block){} } @container card (width > 30px){} @page :left {margin:2px;@top-left{content:'x'}}");
const [ls,l,c,p]=s.cssRules;
ok(ls instanceof CSSLayerStatementRule&&ls.nameList.join()==='a,b');
ok(l instanceof CSSLayerBlockRule&&l.name==='a');
ok(l.cssRules[0] instanceof CSSSupportsRule);
ok(c instanceof CSSContainerRule&&c.containerName==="card"&&c.containerQuery==="(width > 30px)");
ok(p instanceof CSSPageRule&&p.selectorText===":left"&&p.cssRules.length===1,p.cssText);
p.insertRule('@bottom-left{content:"y"}');p.deleteRule(1);
ok(p.cssRules.length===1&&p.cssText.includes("margin:2px"));
"#,
    );
}
#[test]
fn secure_without_device_host() {
    check(
        r#"
ok(Notification.permission==="denied"&&await Notification.requestPermission()==="denied");
ok(!navigator.vibrate(20)&&!navigator.canShare({text:"hello"}));
const denied=await new Promise(resolve=>navigator.geolocation.getCurrentPosition(()=>resolve(false),e=>resolve(e.code===e.PERMISSION_DENIED)));
ok(denied);
try{await navigator.share({text:"a"});ok(false)}catch(e){ok(e.name==="AbortError")}
const i=d.createElement("input");i.type="file";throws("NotAllowedError",()=>i.showPicker());"#,
    );
}

#[test]
fn matrix_point_and_quad_records_are_distinct_and_serialize_by_value() {
    check(
        r#"
const p=new DOMPoint(1,2), r=new DOMMatrix().translate(3,4), q=DOMQuad.fromRect({width:4,height:3});
throws("TypeError",()=>DOMMatrix.prototype.setMatrixValue.call(p,"scale(2)"));
throws("TypeError",()=>DOMMatrixReadOnly.prototype.inverse.call(p));
throws("TypeError",()=>DOMPointReadOnly.prototype.toJSON.call(r));
throws("TypeError",()=>DOMQuad.prototype.getBounds.call(r));
throws("TypeError",()=>Object.getOwnPropertyDescriptor(DOMPoint.prototype,"z").set.call(r,8));
throws("TypeError",()=>DOMMatrix.fromFloat64Array(new Float32Array(6)));
throws("TypeError",()=>DOMMatrix.fromFloat32Array(new Float32Array(5)));
const values=new Float32Array([1,0,0,1,7,9]);
values[Symbol.iterator]=()=>{throw Error("unexpected iteration")};
const snapshot=DOMMatrixReadOnly.fromFloat32Array(values).toJSON();
ok(snapshot.m41===7&&snapshot.f===9&&snapshot.is2D&&!snapshot.isIdentity,"matrix snapshot");
const before=q.toJSON();
q.p3.x=8;
ok(before.p3.x===4&&q.getBounds().width===8&&JSON.parse(JSON.stringify(q)).p3.x===8,"quad snapshot");
ok(p.x===1&&r.m11===1&&r.m41===3,"unchanged");
let reads=0;
const once={valueOf(){reads++;return 2}};
const u=DOMMatrix.fromMatrix({m13:once,get is2D(){reads++;return false}});
u.m23=once;
u.scaleSelf(once);
ok(reads===4&&u.m13===4&&u.m23===4,"single conversions");
throws("TypeError",()=>DOMMatrix.fromMatrix({m12:2,b:3}));
throws("TypeError",()=>DOMMatrix.fromMatrix({m13:1,is2D:true}));
"#,
    );
}

#[test]
fn form_lookups_and_radios_use_the_real_control_state() {
    check(
        r###"

    m.innerHTML='<form><input type=radio name=g checked value=a><input type=radio name=g value=b><input name=x></form>';
    const f=m.firstChild,l=f.elements,rad=l.namedItem("g"),one=f[0],two=f[1],x=f[2];
    const fail=()=>{throw Error("unexpected page property")};
    const trap=(o,k)=>Object.defineProperty(o,k,{get:fail,set:fail,configurable:true});
    trap(l,"namedItem");trap(NodeList.prototype,"length");trap(NodeList.prototype,"item");
    trap(rad,Symbol.iterator);trap(f,"elements");
    for(const n of [one,two])for(const k of ["type","value","checked"])trap(n,k);
    ok(f.x===x && l.x===x && l[0]===one && f[1]===two,"original form lookup");
    ok(rad.value==="a" && f.g.value==="a" && l.g.value==="a","private read");
    rad.value="b";
    ok(rad.value==="b" && f.g.value==="b" && l.g.value==="b","private edit");
    rad.value={toString(){two.remove(); return "a"}};
    ok(f.g===one && rad.value==="a","live after conversion");
    trap(d,"embeds");
    ok(d.plugins===Object.getOwnPropertyDescriptor(Document.prototype,"embeds").get.call(d),"plugins");
    "###,
    );
}

#[test]
fn form_collections_brand_before_coercion_and_skip_non_radios() {
    check(
        r###"

    m.innerHTML='<form><input name=g value=wrong><input type=radio name=g checked><input type=radio name=g value=""></form>';
    const f=m.firstChild,l=f.elements,rad=l.g,bad={toString(){throw Error("coerced")}};
    const {get,set}=Object.getOwnPropertyDescriptor(RadioNodeList.prototype,"value");
    const named=HTMLFormControlsCollection.prototype.namedItem;
    ok(rad.value==="on","default value");
    rad.value="wrong";ok(rad.value==="on","non-radio skipped");
    rad.value="";ok(rad[2].checked && rad.value==="","empty value");
    throws("TypeError",()=>get.call(m.childNodes));
    throws("TypeError",()=>set.call(l,bad));
    throws("TypeError",()=>named.call(rad,bad));
    throws("TypeError",()=>named.call(l));
    throws("TypeError",()=>Object.getOwnPropertyDescriptor(HTMLFormElement.prototype,"elements").get.call(m));
    throws("TypeError",()=>Object.getOwnPropertyDescriptor(HTMLDataListElement.prototype,"options").get.call(f));
    ok(l.namedItem("")===null && l.namedItem("unknown")===null,"no match");
    for(const ctor of [RadioNodeList,HTMLFormControlsCollection,HTMLOptionsCollection]){
        Object.setPrototypeOf(ctor,class { constructor(){throw Error("swapped superclass")} });
        throws("TypeError",()=>new ctor());
    }
    "###,
    );
}

#[test]
fn specialized_collections_keep_their_own_receiver_on_symbol_lookups() {
    check(
        r###"

    m.innerHTML='<form><select name=pet><option>cat</option></select></form>';
    const f=m.firstChild,els=f.elements,opts=f.pet.options,key=Symbol();
    Object.defineProperty(HTMLCollection.prototype,key,{get(){return this},configurable:true});
    ok(els[key]===els && opts[key]===opts,"public receiver");
    for(const l of [els,opts]){
        const parent=Object.getPrototypeOf(l);
        Object.setPrototypeOf(l,null);
        ok(!(key in l) && l[key]===undefined,"hidden list stays private");
        Object.setPrototypeOf(l,parent);
        ok(l.length===1 && [...l].length===1,"iteration");
    }
    "###,
    );
}
