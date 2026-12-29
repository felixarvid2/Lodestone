use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};
fn check(src: &'static str) {
    std::thread::Builder::new().stack_size(128<<20).spawn(move||{
        let d=lode_html::parse_document("<!doctype html><body><main><p id=a>one</p><p id=b>two</p></main>").document;
        // Some of these fill a sheet to its limits, which takes a loaded machine a while.
        let deadline=Some(std::time::Duration::from_secs(30));
        let mut c=JsContext::new(Limits{deadline,..Limits::default()});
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
 ok(s[Symbol.iterator]===Array.prototype.values&&f[Symbol.iterator]===Array.prototype.values,"iterator");
 ok([...f][0]===s&&[...s][0]===l.cat,"indexed elements");
 const live=s[Symbol.iterator]();
 ok(l instanceof HTMLOptionsCollection&&s[0]===l.cat&&s.namedItem("cat")===s.item(0),"option lookup");
 const o=new Option("Dog","d",true,true);s.add(o,0);
 ok(live.next().value===o&&live.next().value===l.cat&&live.next().done,"live iteration");
 ok(o.index===0&&o.text==="Dog"&&o.label==="Dog"&&o.form===f&&o.defaultSelected,"new option");
 l.selectedIndex=1;ok(selected.length===1&&selected[0]===l.cat&&s.value==="Cat","select");
 s.multiple=true;s.size=4;l[0]=new Option("Fish");s[3]=new Option("X");
 ok(l.length===4&&l[0].text==="Fish"&&s.size===4&&s[3].index===3,"assign");
 l.remove(1);l.length=1;s.length=2;ok(l.length===2&&s.type==="select-multiple","length");
 throws("QuotaExceededError",()=>l.length=20001);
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
fn web37_streams_null_watermark() {
    check(
        r###"
let reads=0,desired;
const strategy={get highWaterMark(){reads++;return null}};
new ReadableStream({start(c){desired=c.desiredSize}},strategy);
const w=new WritableStream({},strategy).getWriter();
ok(reads===2&&desired===0&&w.desiredSize===0,"zero watermark");
ok(new WritableStream().getWriter().desiredSize===1,"default watermark");
"###,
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
fn web37_intl_integer_width() {
    check(
        r###"
const f=new Intl.NumberFormat("en",{minimumIntegerDigits:5.8});
ok(f.format(-1.25)==="-00,001.25"&&f.resolvedOptions().minimumIntegerDigits===5,"group after padding");
ok(f.formatToParts(99.9999).map(p=>p.value).join("")==="00,100","round before padding");
ok((1).toLocaleString("en",{minimumIntegerDigits:21,useGrouping:false}).length===21,"upper limit");
for(const v of [0,22,NaN])throws("RangeError",()=>new Intl.NumberFormat("en",{minimumIntegerDigits:v}));
"###,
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
fn web37_intl_hour_cycle() {
    check(
        r###"
for(const [hourCycle,mid,noon] of [["h11","00","00"],["h12","12","12"],["h23","00","12"],["h24","24","12"]]){
    const f=new Intl.DateTimeFormat("en",{hour:"2-digit",hourCycle,timeZone:"UTC"});
    ok(f.resolvedOptions().hourCycle===hourCycle&&f.formatToParts(0)[0].value===mid&&f.formatToParts(43200000)[0].value===noon,hourCycle);
}
ok(new Date(0).toLocaleTimeString("en",{hourCycle:"h24",hour12:false,hour:"2-digit",timeZone:"UTC"})==="00","precedence");
throws("RangeError",()=>new Intl.DateTimeFormat("en",{hourCycle:"h10"}));
"###,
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
fn web37_collator_punctuation() {
    check(
        r###"
const c=new Intl.Collator("en",{ignorePunctuation:true,numeric:true});
ok(c.compare("v-02","v 2")===0&&c.resolvedOptions().ignorePunctuation,"numeric");
ok("a.b".localeCompare("ab","en",{ignorePunctuation:true})===0,"localeCompare");
ok(c.compare("a+b","ab")!==0&&new Intl.Collator().compare("a-b","ab")!==0,"significant");
throws("RangeError",()=>c.compare("-".repeat(65537),""));
"###,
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
ok(p.cssRules.length===1&&p.cssText.includes("margin: 2px;"));
"#,
    );
}
#[test]
fn scope_rule_and_its_limits() {
    check(
        r#"
const s=new CSSStyleSheet();
s.replaceSync('@scope (.card) to (.slot) { p { color: red } @scope (> .inner) to (:scope > .stop) { b { color: blue } } } @scope { :scope { color: green } } @scope to (.end) { i {} }');
const [a,b,c,d]=s.cssRules;
ok(a instanceof CSSScopeRule&&a instanceof CSSGroupingRule&&a.start==='.card'&&a.end==='.slot','start and end');
ok(a.cssRules.length===2&&a.cssRules[0].selectorText==='p'&&a.cssRules[1] instanceof CSSScopeRule,'children');
ok(a.cssRules[1].start==='> .inner'&&a.cssRules[1].end===':scope > .stop'&&a.cssRules[1].cssRules[0].selectorText==='b','nested');
ok(b.start===null&&b.end===null&&b.cssRules[0].selectorText===':scope','prelude-less');
ok(c.start===null&&c.end==='.end'&&c.cssRules.length===1,'limit only');
ok(a.cssText.startsWith('@scope (.card) to (.slot) {')&&a.cssText.includes('@scope (> .inner) to (:scope > .stop)'),a.cssText);
ok(b.cssText.startsWith('@scope {')&&c.cssText.startsWith('@scope to (.end) {'),'serialize');
const bad=new CSSStyleSheet();
bad.replaceSync('@scope () { p {} } @scope (.a) to { b {} } @scope (.a) to (.b) extra { c {} } @scope (.a::before) { d {} } @scope (.a); p { color: green }');
ok(bad.cssRules.length===1&&bad.cssRules[0] instanceof CSSStyleRule,'malformed dropped');
for(const css of ['@scope () {}','@scope (.a) to {}','@scope (.a) (.b) {}','@scope (.a::before) {}','@scope (.a);','@scope (.a) to (.b) x {}'])
    throws('SyntaxError',()=>bad.insertRule(css,0));
ok(bad.cssRules.length===1,'refused insertions change nothing');
const top=new CSSStyleSheet();
throws('SyntaxError',()=>top.insertRule('@scope (> .a) {}',0));
const nested=new CSSStyleSheet();
nested.replaceSync('@scope { @scope (> .a) { p {} } }');
ok(nested.cssRules[0].cssRules[0].start==='> .a','relative nested start');
const via=new CSSStyleSheet();
via.replaceSync('@scope (.a) { @media screen { @scope (> .b) { p {} } } }');
ok(via.cssRules[0].cssRules[0] instanceof CSSMediaRule&&via.cssRules[0].cssRules[0].cssRules[0].start==='> .b','relative through media');
throws('IndexSizeError',()=>a.insertRule('.y {}',3));
throws('IndexSizeError',()=>a.deleteRule(2));
ok(a.insertRule('.x { color: lime }',1)===1&&a.cssRules[1].selectorText==='.x'&&a.cssRules.length===3,'insert');
a.deleteRule(1);
ok(a.cssRules.length===2&&a.cssRules[0].selectorText==='p','delete');
const lim=new CSSStyleSheet();
lim.replaceSync('@scope { '+'a{width:1px}'.repeat(32767)+' }');
const sc=lim.cssRules[0];
ok(sc.cssRules.length===32767,'one less');
ok(sc.insertRule('b{width:2px}',32767)===32767&&sc.cssRules.length===32768,'full');
throws('QuotaExceededError',()=>sc.insertRule('c{width:3px}',32768));
sc.deleteRule(32767);
ok(sc.cssRules.length===32767&&sc.insertRule('c{width:3px}',32767)===32767,'recover');
let css='';
for(let i=0;i<16;i++)css+='@scope {';
for(let i=0;i<16;i++)css+='}';
const deep=new CSSStyleSheet();
deep.replaceSync(css);
let at=deep.cssRules[0];
for(let i=1;i<16;i++)at=at.cssRules[0];
ok(at instanceof CSSScopeRule,'16 nested scopes');
throws('QuotaExceededError',()=>at.insertRule('@scope {}',0));
const nsheet=new CSSStyleSheet();
nsheet.replaceSync('.a { @scope (&.b) to (& .lim) { color: red; p { color: blue } } }');
const nstyle=nsheet.cssRules[0], nscope=nstyle.cssRules[0];
ok(nscope instanceof CSSScopeRule && nscope.start==='&.b' && nscope.end==='& .lim','nested in style rule');
ok(nscope.cssRules.length===2 && nscope.cssRules[0] instanceof CSSNestedDeclarations && nscope.cssRules[1].selectorText==='& p','nested children');
throws('SyntaxError',()=>nstyle.insertRule('@scope () {}',1));
throws('SyntaxError',()=>nstyle.insertRule('@scope (p::before) {}',1));
nstyle.insertRule('@scope (.c) { b {} }',1);
ok(nstyle.cssRules.length===2 && nstyle.cssRules[1].start==='.c','insert nested scope');
"#,
    );
}
#[test]
fn web37_supported_locales_options() {
    check(
        r###"
for(const C of [Intl.Collator,Intl.NumberFormat,Intl.Segmenter,Intl.ListFormat,Intl.PluralRules,Intl.RelativeTimeFormat,Intl.DateTimeFormat]){
    let order="";
    const r=C.supportedLocalesOf([{toString(){order+="l";return "en-us"}}],{get localeMatcher(){order+="m";return "lookup"}});
    ok(order==="lm"&&r.join()==="en-US","options order");
    throws("RangeError",()=>C.supportedLocalesOf([],{localeMatcher:"bad"}));
    throws("TypeError",()=>C.supportedLocalesOf([],null));
}
"###,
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
fn web37_path_construction() {
    check(
        r###"
let reads=0;
const path=new Path2D({toString(){reads++;return "M0 0 L8 0 L8 8 L0 8 Z"}});
ok(reads===1,"one string conversion");
Path2D.prototype.addPath=()=>{throw Error("public hook")};
const copy=new Path2D(path),ctx=d.createElement("canvas").getContext("2d");
path.rect(10,10,5,5);
ok(ctx.isPointInPath(copy,3,3)&&!ctx.isPointInPath(copy,12,12),"snapshot");
throws("TypeError",()=>new Path2D(Symbol()));
"###,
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
fn web37_gradient_stops() {
    check(
        r###"
const g=d.createElement("canvas").getContext("2d").createLinearGradient(0,0,1,1);
let reads=0;const bad={toString(){reads++;return "red"}};
throws("TypeError",()=>g.addColorStop(Infinity,bad));
throws("TypeError",()=>g.addColorStop.call({},0,bad));
ok(!reads,"early rejection");
throws("TypeError",()=>g.addColorStop(0));
throws("TypeError",()=>g.addColorStop(0,Symbol()));
throws("IndexSizeError",()=>g.addColorStop(1.1,"red"));
throws("SyntaxError",()=>g.addColorStop(1,"not-a-color"));
g.addColorStop(1,bad);ok(reads===1,"valid stop");
"###,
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
fn web37_gradient_coordinates() {
    check(
        r###"
const ctx=d.createElement("canvas").getContext("2d");
let trace="";const v=n=>({valueOf(){trace+=n;return n}});
ctx.createRadialGradient(v(0),v(1),v(2),v(3),v(4),v(5));
ok(trace==="012345","order");
throws("TypeError",()=>ctx.createLinearGradient(0,NaN,v(6),0));
throws("TypeError",()=>ctx.createConicGradient(Infinity,v(7),1));
throws("TypeError",()=>ctx.createRadialGradient(0,0,-1,0,0,Infinity));
ok(trace==="012345","early stop");
throws("IndexSizeError",()=>ctx.createRadialGradient(0,0,-1,0,0,1));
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
fn web37_offscreen_dimension_range() {
    check(
        r###"
throws("TypeError",()=>new OffscreenCanvas(2));
const o=new OffscreenCanvas(4.5,2);
for(const n of [NaN,Infinity,-1,2**32+1]){
    throws("TypeError",()=>new OffscreenCanvas(n,1));
    throws("TypeError",()=>{o.height=n});
}
throws("QuotaExceededError",()=>{o.width=16385});
ok(o.width===4&&o.height===2,"atomic resize");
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

#[test]
fn web37_canvas_image_data_size() {
    check(
        r###"
const ctx=d.createElement("canvas").getContext("2d");
const image=ctx.createImageData(4294967294,-3.4);
ok(image.width===2&&image.height===3,"signed dimensions");
image.data[1]=123;
const blank=ctx.createImageData(image);
ok(blank.width===2&&blank.height===3&&!blank.data[1],"fresh buffer");
throws("TypeError",()=>ctx.createImageData(1));
throws("IndexSizeError",()=>ctx.createImageData(0,1));
"###,
    );
}

#[test]
fn option_edits_use_the_owner_and_original_dom_operations() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<select><optgroup><option>x</option></optgroup></select>","text/html");
    const s=other.querySelector("select"),opts=s.options,g=s.firstChild;
    const o=other.createElement("option"), old=opts[0], k=other.createElement("option");
    const foreign=d.createElement("option");
    const trap=(o,k)=>Object.defineProperty(o,k,{get(){throw Error("override "+k)},configurable:true});
    const {get:length,set:fit}=Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,"length");
    for(const key of ["options","length","contains","selectedIndex"])trap(s,key);
    for(const key of ["contains","textContent","replaceWith","parentNode"])trap(old,key);
    for(const key of ["length","item","remove","namedItem"])trap(opts,key);
    for(const key of ["createElement","createDocumentFragment"])trap(d,key);
    Object.defineProperty(HTMLOptionElement,Symbol.hasInstance,{value(){throw Error("instanceof")}});
    s.add(o,old);
    ok(o.parentNode===g && o.index===0 && length.call(s)===2,"add before");
    opts[1]=k;ok(k.parentNode===g && k.index===1 && s.item(1)===k,"replace");
    k.id="key";ok(s.namedItem("key")===k && s.key===k,"named item");
    opts.selectedIndex=1;ok(opts.selectedIndex===1 && k.selected,"index");
    s.remove(0); fit.call(s,3);
    ok(length.call(s)===3 && opts[0]===k && opts[2].ownerDocument===other,"owner");
    s[4]=o;ok(length.call(s)===5 && s[4]===o,"pad");
    s[1]=null;ok(length.call(s)===4 && o.index===3,"delete");
    throws("WrongDocumentError",()=>s[6]=foreign);
    ok(length.call(s)===4 && !foreign.parentNode,"reject before padding");
    "###,
    );
}

#[test]
fn option_edits_validate_receivers_and_keep_real_text() {
    check(
        r###"

    const s=d.createElement("select"), l=s.options, o=d.createElement("option"), p=HTMLSelectElement.prototype;
    const bad={valueOf(){throw Error("coerced")}};
    for(const key of ["add","item","remove","namedItem"])throws("TypeError",()=>p[key].call(a,bad));
    throws("TypeError",()=>Object.getOwnPropertyDescriptor(p,"length").set.call(a,bad));
    throws("TypeError",()=>Object.getOwnPropertyDescriptor(p,"size").get.call(a));
    throws("TypeError",()=>s.add(Object.create(HTMLOptionElement.prototype)));
    throws("TypeError",()=>l[1]=Object.create(HTMLOptionElement.prototype));
    throws("TypeError",()=>HTMLOptionsCollection.prototype.remove.call(s,0));
    throws("TypeError",()=>l.add(a));
    throws("TypeError",()=>s.item());
    throws("TypeError",()=>s.namedItem());
    throws("NotFoundError",()=>s.add(o,b));
    throws("QuotaExceededError",()=>l[20000]=o);
    ok(l.length===0 && !o.parentNode,"atomic");
    const script=d.createElement("script");script.textContent="ignored";
    o.append("\u00a0  dog\t",script,"\n bark \u00a0");
    Object.defineProperty(o,"textContent",{get(){throw Error("bad text")}});
    const text=Object.getOwnPropertyDescriptor(HTMLOptionElement.prototype,"text");
    Object.defineProperty(o,"text",{get(){throw Error("bad getter")}});
    ok(text.get.call(o)==="\u00a0 dog bark \u00a0" && o.label===text.get.call(o),"ASCII whitespace");
    text.set.call(o,null);
    ok(o.label==="null","DOMString");
    o.label="";ok(o.label==="","empty label");
    throws("TypeError",()=>text.get.call(a));
    s.add(o); l[0]=o;ok(s[0]===o && l.length===1,"same option");
    l.remove(-1);ok(l.length===1,"negative");
    const other=d.createElement("option");
    l.add(other,{valueOf(){l.remove(0);return 0}});
    ok(l.length===1 && l[0]===other,"reentrant reference");
    const group=d.createElement("optgroup");group.append(s);
    throws("HierarchyRequestError",()=>s.add(group));
    "###,
    );
}

#[test]
fn option_constructor_and_size_do_not_follow_page_accessors() {
    check(
        r###"

    const proto=HTMLOptionElement.prototype;
    const fail=()=>{throw Error("page hook")};
    const get=Object.getOwnPropertyDescriptor(proto,"text").get;
    for(const k of ["defaultSelected","value","selected","text"])
        Object.defineProperty(proto,k,{get:fail,set:fail,configurable:true});
    String.prototype.trim=String.prototype.replace=RegExp.prototype.exec=globalThis.parseInt=fail;
    const o=new Option("  hi\nx\t",0,true,false), s=d.createElement("select");
    ok(get.call(o)==="hi x" && o.getAttribute("value")==="0" && o.hasAttribute("selected"),"original setters");
    s.setAttribute("size","  +7rest");ok(s.size===7,"nonnegative integer");
    s.setAttribute("size","3.5");ok(s.size===3,"fraction");
    s.setAttribute("size","-1");ok(s.size===0,"negative");
    "###,
    );
}

#[test]
fn failed_option_padding_is_atomic_for_foreign_nodes() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<option>foreign</option>","text/html");
    const s=d.createElement("select"), foreign=other.querySelector("option");
    const changes=new MutationObserver(()=>{});
    changes.observe(s,{childList:true});
    throws("WrongDocumentError",()=>s.options[4]=foreign);
    ok(s.length===0 && changes.takeRecords().length===0,"partial padding");
    const o=d.createElement("option");o.append(s);
    throws("HierarchyRequestError",()=>s[2]=o);
    ok(s.length===0 && changes.takeRecords().length===0,"cycle");
    const r=d.createRange();r.selectNodeContents(s);
    s.length=3;
    const records=changes.takeRecords();
    ok(records.length===1 && records[0].addedNodes.length===3 && r.endOffset===0,"single batch");
    throws("QuotaExceededError",()=>s.length=20001);
    ok(s.length===3 && changes.takeRecords().length===0,"limit");
    "###,
    );
}

#[test]
fn option_insertion_cannot_cross_a_template_boundary() {
    check(
        r###"

    const s=d.createElement("select"),template=d.createElement("template"),o=new Option("A");
    template.innerHTML="<option>B</option>";s.append(template);
    const ref=template.content.firstChild;
    throws("NotFoundError",()=>s.add(o,ref));
    throws("NotFoundError",()=>s.add(o,s));
    throws("TypeError",()=>s.add(o,d.createComment("x")));
    ok(o.parentNode===null && s.length===0 && template.content.firstChild===ref,"unmodified");
    const alt=new DOMParser().parseFromString("<p/>","text/html");
    o.value={toString(){alt.adoptNode(o);return "v"}};
    ok(o.ownerDocument===alt && o.value==="v","value follows adoption");
    s.length={valueOf(){alt.adoptNode(s);return 1}};
    ok(s.ownerDocument===alt && s.lastChild.ownerDocument===alt,"length follows adoption");
    s.add(o);s.selectedIndex={valueOf(){d.adoptNode(s);return 1}};
    ok(s.ownerDocument===d && s.value==="v","selection follows adoption");
    "###,
    );
}

#[test]
fn form_collections_use_install_time_primitives_on_first_access() {
    check(
        r###"

    m.innerHTML='<form><select name=pet><option>cat</option></select><input name=g type=radio value=a checked><input name=g type=radio value=b></form>';
    const f=m.firstChild,s=f.firstChild, bad=()=>{throw Error("page hook")};
    const progress=d.createElement("progress");
    const H=HTMLCollection,L=NodeList,I=HTMLOptionElement;
    Object.freeze(HTMLFormElement.prototype);
    Object.freeze(HTMLSelectElement.prototype);
    Object.defineProperty(s,"options",{get:bad});
    Object.defineProperty(f,"elements",{get:bad});
    for(const n of ["HTMLCollection","NodeList","HTMLOptGroupElement","HTMLSelectElement",
        "HTMLFormElement","HTMLDataListElement","HTMLTimeElement","HTMLProgressElement",
        "HTMLOptionElement","HTMLMeterElement","HTMLDataElement","WeakMap","Proxy","TypeError"]){
        Object.defineProperty(globalThis,n,{get:bad,configurable:true});
    }
    H.prototype.item=H.prototype.namedItem=L.prototype.item=bad;
    Object.create=Reflect.has=Object.setPrototypeOf=Math.min=Number.isFinite=bad;
    Element.prototype.getAttribute=Element.prototype.toggleAttribute=Document.prototype.createElement=bad;
    ok(f.pet===s && s[0].text==="cat" && f.g.value==="a","first read");
    const radios=f.g;
    ok(radios instanceof RadioNodeList && radios instanceof L,"captured inheritance");
    s[1]=new Option("dog","d",true,true);
    ok(s.item(1) instanceof I && s.item(1).text==="dog","first write");
    progress.max=4;progress.value=2;
    Object.defineProperty(progress,"value",{get:bad});
    Object.defineProperty(progress,"max",{get:bad});
    ok(progress.position===0.5,"internal progress state");
    const set=Object.getOwnPropertyDescriptor(Object.getPrototypeOf(progress),"max").set;
    try{set.call(f,{valueOf:bad});throw Error("accepted")}catch(e){if(e.name!=="TypeError")throw e}
    "###,
    );
}

#[test]
fn option_scan_rejects_unreadable_padding_without_creating_hidden_nodes() {
    check(
        r#"
        const s=d.createElement("select"), l=s.options;
        s.length=16384;
        const last=l[16383], o=new Option("extra");
        s.selectedIndex=16383;
        const changes=new MutationObserver(()=>{});
        changes.observe(s,{childList:true,subtree:true});
        for(let i=0;i<3;i++){
            throws("QuotaExceededError",()=>s.length=16385);
            throws("QuotaExceededError",()=>l.length=20000);
            throws("QuotaExceededError",()=>l[16384]=o);
            throws("QuotaExceededError",()=>s[16385]=o);
            throws("QuotaExceededError",()=>s.add(o,0));
            l.length=16384;
        }
        ok(s.childNodes.length===16384 && !o.parentNode && changes.takeRecords().length===0,"partial growth");
        ok(last.selected && last.index===16383 && l.selectedIndex===16383,"selection changed");
        l.add(last,0);
        ok(last.index===0 && last.selected && s.length===16384,"move at capacity");
        l[16383]=o; o.selected=true;
        ok(l.length===16384 && s[16383]===o && s.value==="extra","replace at capacity");
        l.length=2;s.length=16384;l.length=0;
        ok(!s.firstChild && s.selectedIndex===-1,"shrink after growth");
        "#,
    );
}

#[test]
fn option_scan_charges_text_groups_and_their_children_before_mutating() {
    check(
        r#"
        const s=d.createElement("select"), l=s.options;
        const g=d.createElement("optgroup"), pick=new Option("pick","value");
        g.append(" ",pick);s.append(" ",g);
        l.length=16381;
        ok(s.length===16381 && s[16380].index===16380,"exact fit");
        throws("QuotaExceededError",()=>s.length=16382);
        const next=new Option("new");
        throws("QuotaExceededError",()=>l[16381]=next);
        throws("QuotaExceededError",()=>l.add(next,pick));
        ok(!next.parentNode && s.length===16381,"invisible option inserted");
        s.add(pick);
        ok(pick.index===16380 && s.length===16381,"move out of optgroup");
        l.length=16379;
        const extra=d.createElement("optgroup");
        extra.append(next,new Option("too much"));
        throws("QuotaExceededError",()=>s.add(extra));
        ok(extra.parentNode===null,"oversized group moved");
        extra.lastChild.remove();
        s.add(extra);
        ok(next.index===16379 && s[16379]===next,"group at limit");
        "#,
    );
}

#[test]
fn option_scan_detects_a_truncated_list_from_markup_before_changing_length() {
    check(
        r#"
        const s=d.createElement("select");
        s.innerHTML="<option></option>".repeat(16385);
        const l=s.options;
        ok(l.length===16384 && s.childNodes.length===16385,"bounded option scan");
        throws("QuotaExceededError",()=>l.length=16385);
        throws("QuotaExceededError",()=>s.length=1);
        ok(s.childNodes.length===16385,"partial shrink");
        s.lastChild.remove();
        l.length=1;
        ok(s.length===1 && s.childNodes.length===1,"recovery");
        "#,
    );
}

#[test]
fn imports_use_tokenized_urls_and_predeclared_layers() {
    check(
        r#"
        const style=d.createElement("style");
        style.textContent="@layer a, b; p {color:red}";
        d.body.append(style);
        const sheet=style.sheet;
        sheet.insertRule('@import url( "with ) space.css" ) layer(b.inner) supports(unknown: value);',1);
        const rule=sheet.cssRules[1];
        ok(rule.href==="with ) space.css" && rule.layerName==="b.inner",rule.cssText);
        sheet.insertRule('@import "x" layer;',2);
        sheet.insertRule('@import "y";',3);
        ok(sheet.cssRules[2].layerName==="" && sheet.cssRules[3].layerName===null);
        throws("HierarchyRequestError",()=>sheet.insertRule("p{}",2));
        throws("HierarchyRequestError",()=>sheet.insertRule('@import "last";',5));
        throws("SyntaxError",()=>sheet.insertRule('@import url("bad" other);',0));
        ok(sheet.cssRules.length===5);
    "#,
    );
}

#[test]
fn cssom_text_of_nested_rules_stays_live() {
    check(
        r##"
const source="@media screen and (min-width:400px){a,b>c{opacity:.5;color:#369}b{}@supports (opacity:0){a{color:red}}}";
const el=d.createElement("style");el.textContent=source;d.body.append(el);
const media=el.sheet.cssRules[0],rule=media.cssRules[0];
const head="@media screen and (min-width: 400px) {\n  ";
const tail="\n  b { }\n  @supports (opacity:0) {\n  a { color: red; }\n}\n}";
const first="a, b > c { opacity: 0.5; color: rgb(51, 102, 153); }";
ok(media.cssText===head+first+tail,media.cssText);
ok(media.conditionText===media.media.mediaText && media.conditionText==="screen and (min-width: 400px)","media");
ok(rule.selectorText==="a, b > c" && rule.cssText===first,"selector");
const st=rule.style;
ok(st.cssText==="opacity: 0.5; color: rgb(51, 102, 153);" && st.parentRule===rule,"declaration");
ok(media.cssText===head+first+tail && el.textContent===source,"read");
st.setProperty("opacity","0.25","important");
rule.selectorText=".x,.y+strong";
const second=".x, .y + strong { color: rgb(51, 102, 153); opacity: 0.25 !important; }";
ok(media.cssText===head+second+tail && rule.cssText===second,media.cssText);
media.deleteRule(2);
media.media.mediaText="(width>=20em),print";
ok(media.cssText==="@media (width >= 20em), print {\n  "+second+"\n  b { }\n}",media.cssText);
ok(el.textContent===source,"original text node");
ok(rule.STYLE_RULE===CSSRule.STYLE_RULE && media.type===rule.MEDIA_RULE,"constants");
rule.style="margin: 1px";
ok(rule.style===st && st.margin==="1px" && st.cssText==="margin: 1px;","PutForwards");
"##,
    );
}

#[test]
fn cssom_text_keeps_quoted_separators_and_important_winners() {
    check(
        r##"
const s=new CSSStyleSheet();
s.replaceSync(String.raw`[a=value] [b ~= 'x' i], .a\,b:has(>a,+b) {
    COLOR:red !important; --Case:  'A;B'  ; margin:0 2PX 0 2px; opacity:.5; bogus:foo; color:green
} @font-face { font-family: 'Font Name';src:local('Font Name'),url("x;y.woff") format('woff'); }
@layer one,two;@page :left { size:A4; margin:2px; @top-left{content:'hi'} }
@keyframes test {from,to{opacity:0}50%{opacity:1}}`);
const [r,f,l,p,k]=s.cssRules;
ok(r.selectorText===String.raw`[a="value"] [b~="x" i], .a\,b:has(> a, + b)`,r.selectorText);
ok(r.style.cssText==="--Case: 'A;B'; margin: 0px 2px; opacity: 0.5; color: red !important;",r.style.cssText);
ok(r.cssText===r.selectorText+" { "+r.style.cssText+" }","consistent");
const src='local("Font Name"), url("x;y.woff") format("woff")';
ok(f.style.getPropertyValue("SRC")===src,f.style.getPropertyValue("src"));
ok(f.cssText==='@font-face { font-family: "Font Name"; src: '+src+'; }',f.cssText);
throws("NoModificationAllowedError",()=>f.style.setProperty("src","url(x)"));
ok(l.cssText==="@layer one, two;",l.cssText);
ok(p.cssText==='@page :left { size: a4; margin: 2px; @top-left { content: "hi"; } }',p.cssText);
ok(k.cssText==="@keyframes test { \n  0%, 100% { opacity: 0; }\n  50% { opacity: 1; }\n}",k.cssText);
"##,
    );
}

#[test]
fn cssom_text_of_repeated_rules_preserves_distinct_objects_and_indices() {
    check(
        r#"
const s=new CSSStyleSheet();
s.replaceSync('@media all {'+'a{color:red}'.repeat(4)+'b{color:green}'+'a{color:red}'.repeat(3)+'}');
const group=s.cssRules[0], children=group.cssRules;
ok(children.length===8 && children[4].selectorText==="b","count");
const first=children[0],second=children[1],last=children[7];
ok(first!==second && first.style!==second.style && first.parentRule===group,"identity");
second.selectorText="p";second.style.color="blue";
ok(first.cssText==="a { color: red; }" && last.cssText===first.cssText,"separate");
ok(second.cssText==="p { color: blue; }" && group.cssText.includes(second.cssText),"mutated");
group.deleteRule(0);
ok(children[0]===second && children[6]===last,"indices");
throws("SyntaxError",()=>s.insertRule("a{}a{}"));
second.selectorText="a{}a";
ok(second.selectorText==="p","single rule");
"#,
    );
}

#[test]
fn cssom_namespace_bindings_are_local_live_and_transactional() {
    check(
        r##"
const s=new CSSStyleSheet(), other=new CSSStyleSheet();
s.replaceSync(String.raw`@namespace 'urn:root';@namespace ns\:odd url("urn:x"); @media screen{ns\:odd|e[ns\:odd|v] {color:red}}`);
const [def,n,group]=s.cssRules;
ok(n instanceof CSSNamespaceRule&&n.type===CSSRule.NAMESPACE_RULE,"type");
ok(def.prefix==="" && def.namespaceURI==="urn:root" && def.cssText==='@namespace url("urn:root");',def.cssText);
ok(n.prefix==="ns:odd" && n.namespaceURI==="urn:x" && n.cssText===String.raw`@namespace ns\:odd url("urn:x");`,n.cssText);
ok(group.cssRules[0].selectorText===String.raw`ns\:odd|e[ns\:odd|v]`,"binding");
throws("SyntaxError",()=>other.insertRule(String.raw`ns\:odd|e {}`));
throws("HierarchyRequestError",()=>group.insertRule("@namespace q 'urn:q';"));
throws("SyntaxError",()=>s.insertRule("@namespace a url(x) b;"));
throws("HierarchyRequestError",()=>s.insertRule("p{}"));
throws("InvalidStateError",()=>s.insertRule("@namespace q 'urn:q';",1));
throws("InvalidStateError",()=>s.deleteRule(0));
ok(s.cssRules.length===3&&s.cssRules[1]===n,"no partial writes");
group.insertRule(String.raw`ns\:odd|*.x {}`,1);
const rule=group.cssRules[1];
rule.selectorText="bad|e";
ok(rule.selectorText===String.raw`ns\:odd|*.x`,"unknown prefix");
rule.selectorText="*|*.y";
ok(rule.selectorText==="*|*.y","wildcard is significant");
s.replaceSync("*|*.y{}");
ok(s.cssRules[0].selectorText===".y"&&rule.selectorText==="*|*.y","retained rule context");
s.deleteRule(0);
s.insertRule("@namespace x 'urn:x';");
s.insertRule("x|e{}",1);
throws("InvalidStateError",()=>s.deleteRule(0));
s.deleteRule(1);s.deleteRule(0);
throws("SyntaxError",()=>s.insertRule("x|e{}"));
s.replaceSync("@media screen {@namespace x url(a); x|e {} b{}}");
ok(s.cssRules[0].cssRules.length===1 && s.cssRules[0].cssRules[0].selectorText==="b","nested");
"##,
    );
}

#[test]
fn media_list_is_live_normalized_and_edited_by_single_queries() {
    check(
        r#"
const sheet=new CSSStyleSheet({media:"SCREEN, print"});
const media=sheet.media;
ok(media instanceof MediaList && media.length===2 && media.toString()==="screen, print","constructed");
sheet.media="PRINT";
ok(media===sheet.media && media[0]==="print" && media[1]===undefined,"forwards");
sheet.replaceSync("@media SCREEN and (min-width:480PX),print,screen and (min-width: 480px) { p{} }");
const r=sheet.cssRules[0], list=r.media;
ok(list.length===3 && list.item(0)==="screen and (min-width: 480px)" && list[2]===list[0],list.mediaText);
ok(list.item(3)===null && list[3]===undefined && !(3 in list) && (0 in list),"bounds");
ok(Object.keys(list).join()==="0,1,2" && !Reflect.deleteProperty(list,"0"),"indexed");
ok(!Reflect.set(list,"0","speech")&&!Reflect.defineProperty(list,"1",{value:"all"}),"readonly");
list.deleteMedium("screen and (min-width:480px)");
ok(list.length===1 && list[0]==="print","all matches");
list.appendMedium("PrInT");
list.appendMedium("screen, speech");
list.deleteMedium("print,print");
ok(list.mediaText==="print","single query and duplicates");
list.appendMedium("bad$");
ok(list.mediaText==="print, not all",list.mediaText);
list.deleteMedium("still$");
throws("NotFoundError",()=>list.deleteMedium("screen"));
throws("TypeError",()=>list.appendMedium());
throws("TypeError",()=>list.deleteMedium());
throws("TypeError",()=>list.item());
r.media="(width>=20em),print";
ok(list===r.media && list.mediaText==="(width >= 20em), print" && r.conditionText===list.mediaText,r.cssText);
ok(r.cssText==="@media (width >= 20em), print {\n  p { }\n}",r.cssText);
list.mediaText=null;
ok(list.length===0 && list.mediaText==="" && r.cssText==="@media  {\n  p { }\n}","empty");
list.mediaText="foo(bar,baz), (unknown: 'a,b')";
ok(list.length===2 && list[0]==="foo(bar,baz)" && list[1]==="(unknown: 'a,b')","nested comma");
"#,
    );
}

#[test]
fn media_list_reentrant_edits_and_limits_preserve_current_state() {
    check(
        r#"
const s=new CSSStyleSheet();
s.replaceSync("@media screen {a{}}");
const r=s.cssRules[0],list=r.media;
list.appendMedium({toString(){list.mediaText="print";return "speech"}});
ok(list.mediaText==="print, speech","reentrant");
list.mediaText=Array(64).fill("screen").join(",");
const text=r.cssText;
throws("QuotaExceededError",()=>list.appendMedium("print"));
throws("QuotaExceededError",()=>{list.mediaText="screen,".repeat(64)+"print"});
ok(list.length===64 && r.cssText===text,"rollback");
list.deleteMedium("screen");
ok(list.length===0,"recover");
list.mediaText="screen) {p{color:red}} @media print";
ok(list.mediaText==="not all" && s.cssRules.length===1 && r.cssRules.length===1,"invalid");
const el=d.createElement("style");el.media="screen";d.head.appendChild(el);
const ownerList=el.sheet.media;
el.setAttribute("media","PRINT, screen");
ok(ownerList.length===2 && ownerList.item(0)==="print","live attribute");
ownerList.deleteMedium("print");
ok(el.getAttribute("media")==="screen","owner write");
"#,
    );
}

#[test]
fn refused_media_and_rule_edits_restore_the_text_used_by_future_adoptions() {
    check(
        r#"
const s=new CSSStyleSheet();
s.replaceSync("p{color:red}");
const root=d.createElement("div").attachShadow({mode:"open"});
root.adoptedStyleSheets=[s];
const sheets=Array(64).fill(s),large="z".repeat(132000);
d.adoptedStyleSheets=sheets;
throws("QuotaExceededError",()=>{s.media.mediaText=large;});
ok(s.media.mediaText==="","media rollback");
d.adoptedStyleSheets=sheets;
throws("QuotaExceededError",()=>s.insertRule("a{--x:"+large+"}",1));
ok(s.cssRules.length===1,"rule rollback");
d.adoptedStyleSheets=sheets;
s.media="screen";
ok(root.adoptedStyleSheets[0].media.mediaText==="screen","recovery");
s.disabled=true;
s.media=large;
throws("QuotaExceededError",()=>{s.disabled=false;});
ok(s.disabled,"disabled rollback");
s.media="";
s.disabled=false;
"#,
    );
}

#[test]
fn cssom_counter_descriptors_remain_live_and_reject_invalid_edits() {
    check(
        r##"
const s=new CSSStyleSheet();
s.replaceSync("@counter-style Ab {system:fixed 3; symbols:'X' Y; prefix:'('; suffix:'A; B'; range:infinite 20,30 infinite;pad:'0' 3; fallback:DECIMAL} @counter-style decimal {symbols:A}");
const r=s.cssRules[0];
ok(s.rules===s.cssRules && s.cssRules.length===1 && r instanceof CSSCounterStyleRule && r.type===CSSRule.COUNTER_STYLE_RULE,"type");
ok(r.cssText==='@counter-style Ab { system: fixed 3; symbols: "X" Y; prefix: "("; suffix: "A; B"; pad: 3 "0"; range: infinite 20, 30 infinite; fallback: decimal; }',r.cssText);
const before=r.cssText;
r.system="cyclic";r.name="decimal";r.range="1 0";r.prefix="bad value";r.symbols="A; suffix:'x'";r.pad="65 'x'";
ok(r.cssText===before,"validation");
r.name="NewName";r.system="fixed 7";r.negative="'(' ')'";r.speakAs="words";r.additiveSymbols="'X' 10, V 5, I 1";
ok(r.name==="NewName" && r.cssText.startsWith("@counter-style NewName { system: fixed 7;"),r.cssText);
ok(r.negative==='"(" ")"' && r.additiveSymbols==='10 "X", 5 V, 1 I' && r.speakAs==="words","descriptors");
r.name={toString(){r.suffix="'!'";return "Retained"}};
ok(r.suffix==='"!"' && r.name==="Retained","reentrant");
throws("SyntaxError",()=>s.insertRule("@counter-style none { symbols:A }"));
s.replaceSync("@media screen { @counter-style foo { system: numeric; symbols: A B } @counter-style bar { system: extends decimal } }");
const group=s.cssRules[0],[numeric,extension]=group.cssRules;
numeric.symbols="A";extension.system="extends upper-roman";extension.symbols="X";
ok(numeric.symbols==="A B" && extension.symbols==="" && extension.system==="extends upper-roman","system constraints");
ok(group.cssText.includes("system: extends upper-roman;"),group.cssText);
"##,
    );
}

#[test]
fn cssom_page_and_margin_rules_share_a_live_declaration_without_an_element() {
    check(
        r##"
const s=new CSSStyleSheet();
s.replaceSync("@page :left { size: landscape A4; margin:0 10px; @TOP-RIGHT{content:'Hi';font-size:2em} @herring{} @left-bottom{margin:inherit} column-count:7; }");
const p=s.rules[0], margins=p.cssRules,r=margins[0],style=r.style;
ok(p.selectorText===":left" && p.style.length===6 && p.style.size==="a4 landscape",p.cssText);
ok(margins.length===2 && r instanceof CSSMarginRule && r.name==="top-right" && r.type===CSSRule.MARGIN_RULE,"type");
ok(r.parentRule===p && r.parentStyleSheet===s && style.parentRule===r && style===r.style && style instanceof CSSStyleDeclaration,"identity");
ok(style.length===2 && style.content==='"Hi"' && style.fontSize==="2em",style.cssText);
ok(margins[1].style.length===4 && margins[1].style.marginLeft==="inherit","inherited shorthand");
p.style.marginLeft="3mm";
ok(p.style.margin==="0px 10px 0px 3mm" && p.style.size==="a4 landscape",p.cssText);
style.setProperty("margin","auto","important");
ok(style.getPropertyPriority("margin-left")==="important" && style.length===6,style.cssText);
style.marginLeft="5px";
ok(style.margin==="" && style.marginRight==="auto","mixed priority");
ok(style.removeProperty("margin")==="" && style.length===2,"remove all sides");
style.setProperty("widows","7");
ok(style.widows==="7" && style.item(2)==="widows" && Array.from(style).join()==="content,font-size,widows",style.cssText);
r.style="color:red; content:'x;@left-top{}';";
ok(style.length===2 && style.color==="red" && p.cssText.includes('content: "x;@left-top{}";'),p.cssText);
p.style.setProperty("size","bad; color:black");
ok(p.style.size==="a4 landscape" && !p.style.color,"invalid size");
p.style.marginRight={toString(){p.style.size="letter";return "1in"}};
ok(p.style.size==="letter" && p.style.marginRight==="1in","reentry");
p.selectorText="broken:unknown";
ok(p.selectorText===":left","invalid selector");
p.selectorText="report:RIGHT";
ok(p.selectorText==="report:right",p.selectorText);
"##,
    );
}

#[test]
fn only_margin_boxes_can_be_inserted_in_a_page_rule() {
    check(
        r#"
const s=new CSSStyleSheet();s.replaceSync("@page{} @right-middle{} @page :unknown{}");
const p=s.cssRules[0];
ok(s.cssRules.length===1 && !p.cssRules.length,"outside page");
for(const text of ["@unknown{}","@top-left x{}","@left-top;","@page{}","@media print{}","div{}"])
    throws("SyntaxError",()=>p.insertRule(text));
throws("SyntaxError",()=>s.insertRule("@bottom-right{}"));
const names=["top-left-corner","top-left","top-center","top-right","top-right-corner","right-top","right-middle","right-bottom","bottom-right-corner","bottom-right","bottom-center","bottom-left","bottom-left-corner","left-bottom","left-middle","left-top"];
for(let i=0;i<64;i++){
    const name=names[i%16];
    ok(p.insertRule("@"+name+"{}",i)===i && p.cssRules[i].name===name,name);
}
throws("QuotaExceededError",()=>p.insertRule("@top-right{}"));
p.deleteRule(3);
ok(p.cssRules.length===63 && p.cssRules[3].name==="top-right-corner","delete");
p.insertRule("@top-left{color:green}",3);
ok(p.cssRules[3].style.color==="green","recover");
"#,
    );
}

#[test]
fn detached_rule_trees_keep_their_own_children_and_namespaces() {
    check(
        r#"
const sheet=new CSSStyleSheet(),list=sheet.cssRules;
sheet.replaceSync("@namespace s 'urn:svg'; @media all { @supports(display:flex) { s|rect{color:red} } }");
const m=list[1],g=m.cssRules[0],p=g.cssRules[0],style=p.style;
m.deleteRule(0);
ok(m.parentStyleSheet===sheet && m.cssRules.length===0,"owner");
ok(g.parentStyleSheet===null && g.parentRule===null && p.parentRule===g && p.parentStyleSheet===null,"detached");
const before=m.cssText;
style.color="blue";
g.insertRule("s|circle{}",1);
ok(g.cssText.includes("blue") && g.cssRules[1].parentStyleSheet===null && g.cssRules[1].parentRule===g,"local changes");
ok(m.cssText===before && list===sheet.rules,"sheet unaffected");
m.insertRule({toString(){sheet.deleteRule(1);return "s|text{}"}});
ok(!m.parentStyleSheet && !m.cssRules[0].parentStyleSheet && list.length===1,"conversion removed group");
sheet.deleteRule(0);
sheet.replaceSync("@page :left{@bottom-center{color:red}} @keyframes a{to{color:green}}");
const page=list[0],margin=page.cssRules[0],keys=list[1],to=keys.findRule("to");
sheet.deleteRule(0);
ok(!page.parentStyleSheet && !margin.parentStyleSheet && margin.parentRule===page,"page");
keys.deleteRule("100%");
ok(!to.parentStyleSheet && !to.parentRule && keys.cssRules.length===0,"keyframe");
"#,
    );
}

#[test]
fn replacing_a_sheet_updates_the_list_and_disconnects_old_rules_only_on_success() {
    check(
        r#"
const s=new CSSStyleSheet(),list=s.cssRules;
s.replaceSync("@media screen {a{}}");
const old=list[0],child=old.cssRules[0];
d.adoptedStyleSheets=Array(64).fill(s);
let error="";
try{await s.replace("p{--x:"+"z".repeat(132000)+"}")}catch(e){error=e.name;}
ok(error==="QuotaExceededError" && old===list[0] && old.parentStyleSheet===s && child.parentStyleSheet===s,"rollback");
ok((await s.replace("@import 'no.css'; p{color:red}"))===s && s.cssRules===list && list.length===1 && list[0].selectorText==="p","async");
ok(old.parentStyleSheet===null && child.parentStyleSheet===null && child.parentRule===old,"nested");
const p=list[0];let inner;
s.replaceSync({toString(){s.replaceSync("em{}");inner=list[0];return "b{}"}});
ok(!p.parentStyleSheet && !inner.parentStyleSheet && list[0].selectorText==="b","conversion");
const el=d.createElement("style");el.textContent="a{}";d.head.appendChild(el);
error="";
try{await el.sheet.replace("i{}")}catch(e){error=e.name;}
ok(error==="NotAllowedError" && el.sheet.cssRules[0].selectorText==="a","owner sheet");
throws("TypeError",()=>s.replaceSync());
let second;
Object.defineProperty(s,"then",{get(){if(!second){second=true;second=s.replace("span{}");}return undefined;}});
await s.replace("i{}");
await second;
ok(list[0].selectorText==="span","thenable");
"#,
    );
}

#[test]
fn cssom_indexed_rules_are_live_and_keyframe_names_round_trip() {
    check(
        r##"
const s=new CSSStyleSheet();s.replaceSync('@keyframes "none"{from{opacity:0}to{opacity:1}}');
const list=s.cssRules,k=list[0];
ok(k.name==="none" && k.cssText.startsWith('@keyframes "none"'),k.cssText);
for(const value of ["initial","revert-layer","inherit","default","none","unset",""]){
    k.name=value;
    ok(k.name===value && k.cssText.startsWith('@keyframes "' +value+'"'),k.cssText);
}
ok(k[0]===k.cssRules[0] && k[1].keyText==="100%" && k[2]===undefined,"indexed");
ok(Object.keys(k).join()==="0,1" && Object.keys(list).join()==="0","enumerate");
ok(!Reflect.set(k,"1",42)&&!Reflect.defineProperty(list,"0",{value:null}),"readonly");
k.extra=5;
const from=k[0];k.deleteRule("from");
ok(k.length===1 && !(1 in k) && !from.parentRule && !from.parentStyleSheet && k.extra===5,"live");
ok(k[0]===k.cssRules.item(0) && !Reflect.deleteProperty(k,"0"),"identity");
throws("TypeError",()=>list.item());
const next=list.item({valueOf(){s.replaceSync("em{}");return 0}});
ok(next===list[0] && next.selectorText==="em","convert then read");
ok(!k.parentStyleSheet && k[0].parentRule===k && !k[0].parentStyleSheet,"subtree");
"##,
    );
}

#[test]
fn cssom_feature_maps_update_independently_and_release_detached_rules() {
    check(
        r##"
const s=new CSSStyleSheet();
s.replaceSync("@font-feature-values 'Test Family',X { @annotation { a: 2; } @styleset { x: 1 4; y: 7; x:3 2 } } @font-feature-values X{@styleset{x:3}}");
const [r,other]=s.rules,m=r.styleset;
ok(r instanceof CSSFontFeatureValuesRule && r.type===CSSRule.FONT_FEATURE_VALUES_RULE,"class");
ok(r.fontFamily==='"Test Family", X' && r.annotation.get("a")[0]===2,r.cssText);
ok(r.swash.size===0 && r.characterVariant.size===0 && r.ornaments.size===0 && r.stylistic.size===0,"all maps");
ok(m===r.styleset && m.size===2 && m.get("x").join()==="3,2" && !m.has("X"),"initial");
const copy=m.get("x");copy[0]=20;
ok(m.get("x")[0]===3,"copy");
m.set("x",43);
m.set("z",new Uint16Array([3,5]));
ok(Array.from(m.keys()).join()==="x,y,z" && Array.from(m.values())[2].join()==="3,5","order");
ok([...m][0][1].join()==="43" && other.styleset.get("x")[0]===3,"distinct");
const seen=[];
m.forEach((v,k,map)=>{seen.push(k);if(k==="x"){map.delete(k);map.set("last",4)}});
ok(seen.join()==="x,y,z,last"&&!m.delete("none"),"iteration across edits");
r.fontFamily="New Font, Bar";
ok(r.fontFamily==='"New Font", Bar' && r.cssText.includes("last: 4;"),r.cssText);
s.deleteRule(0);
m.clear();
ok(!r.parentStyleSheet && !m.size && !r.cssText.includes("@styleset") && other.styleset.has("x"),"detached");
"##,
    );
}

#[test]
fn cssom_feature_map_proposals_are_bounded_and_escaped_before_writing() {
    check(
        r##"
const s=new CSSStyleSheet();
s.replaceSync("@font-feature-values A {}");
const r=s.rules[0],m=r.styleset;
let closed=false;
function* many(){try{for(let i=0;i<17;i++)yield i;}finally{closed=true;}}
throws("QuotaExceededError",()=>m.set("tooMany",many()));
ok(closed && !m.size,"iterator close");
throws("QuotaExceededError",()=>m.set("x".repeat(257),1));
throws("QuotaExceededError",()=>{r.fontFamily=Array(65).fill("a").join(",");});
throws("TypeError",()=>m.set("x"));
throws("SyntaxError",()=>s.insertRule("@font-feature-values serif{}"));
m.set("a; } } p { color: red", [1,2]);
r.fontFamily='X"} p {color:red}';
const other=new CSSStyleSheet();
other.replaceSync(s.rules[0].cssText);
ok(other.rules.length===1 && other.rules[0].styleset.size===1,"escape family and key");
let reads=0;
m.set("x",{get [Symbol.iterator](){reads++;m.set("inner",0);return function*(){yield 4;yield -1;}}});
ok(reads===1 && m.has("inner") && m.get("x").join()==="4,4294967295","conversion");
const names=Array.from({length:256},(_,i)=>"a"+i+":1;").join("");
s.replaceSync("@font-feature-values A{@styleset{"+names+"}}");
const big=s.rules[0],saved=big.cssText;
throws("QuotaExceededError",()=>big.swash.set("x",1));
ok(big.cssText===saved && big.styleset.size===256,"rollback");
big.styleset.delete("a0");big.swash.set("x",1);
ok(big.swash.get("x")[0]===1,"recovery");
"##,
    );
}

#[test]
fn cssom_condition_text_is_shared_and_reads_the_internal_rule() {
    check(
        r##"
const s=new CSSStyleSheet();
s.replaceSync("@media SCREEN { @supports(display:block) {} } @container card (width>400px) {} @layer x {}");
const [media,card,layer]=s.cssRules,supports=media.cssRules[0];
const read=Object.getOwnPropertyDescriptor(CSSConditionRule.prototype,"conditionText").get;
for(const r of [media,supports,card]){
    ok(r instanceof CSSConditionRule && r instanceof CSSGroupingRule,"condition inheritance");
    ok(!Object.hasOwn(r.constructor.prototype,"conditionText"),"inherited getter");
}
ok(!(layer instanceof CSSConditionRule),"unconditional layer");
throws("TypeError",()=>read.call(layer));
throws("TypeError",()=>new CSSConditionRule());
ok(read.call(media)==="screen" && read.call(supports)==="(display:block)","text");
media.media.appendMedium("print");
ok(read.call(media)==="screen, print","live media");
ok(card.containerName==="card" && card.conditionText==="card (width > 400px)",card.cssText);
for(const key of ["containerName","conditionText"])Object.defineProperty(card,key,{get(){throw Error(key)}});
ok(card.containerQuery==="(width > 400px)","no public getter");
s.replaceSync("@container foo\\ bar (width>30px) {} @container \\31 a (height<1px) {} @container NOT (width) {} @container title/**/(WIDTH > 2PX) {}");
const [a,b,c,d]=s.rules;
ok(a.containerName==="foo\\ bar"&&a.containerQuery==="(width > 30px)",a.conditionText);
ok(b.containerName==="\\31 a"&&b.containerQuery==="(height < 1px)",b.conditionText);
ok(c.containerName===""&&c.containerQuery==="not (width)",c.conditionText);
ok(d.containerName==="title"&&d.containerQuery==="(width > 2px)",d.conditionText);
ok(!card.parentStyleSheet && read.call(card)==="card (width > 400px)","detached");
"##,
    );
}

#[test]
fn cssom_group_insertion_separates_hierarchy_from_invalid_syntax() {
    check(
        r##"
const s=new CSSStyleSheet();
s.replaceSync("@media screen { @import 'never'; @namespace n url(urn:n); n|x {} [|lang] {} }");
const group=s.rules[0], saved=group.cssText, list=group.cssRules;
ok(list.length===1 && list[0].selectorText==="[lang]",saved);
for(const v of ['@namespace url("urn:x");','@import url("a");','@namespace n "urn:n";'])
    throws("HierarchyRequestError",()=>group.insertRule(v));
for(const v of ['@import x;','@namespace;','@charset "utf-8";','@unknown{}','@import "a"; b{}'])
    throws("SyntaxError",()=>group.insertRule(v));
throws("IndexSizeError",()=>group.insertRule('@import "x";',2));
throws("SyntaxError",()=>s.insertRule('@import "x";'));
ok(group.cssText===saved && group.cssRules===list,"atomic");
throws("SyntaxError",()=>group.insertRule("n|x{}"));
ok(group.insertRule("@layer a;")===0 && group.insertRule("div{}")===0,"allowed rules");
const r=list[0];
r.selectorText="|a[|lang|=sv][*|foo]:not([|alt])";
ok(r.selectorText==='|a[lang|="sv"][*|foo]:not([alt])',r.selectorText);
"##,
    );
}

#[test]
fn cssom_container_conditions_are_bounded_and_do_not_alias_script_dictionaries() {
    check(
        r##"
const s=new CSSStyleSheet();
s.replaceSync("@container name {} @container card/**/not (width) {} @container (width > 3px), Box (height < 10em) {}");
const [single,negated,multi]=s.rules;
ok(single.containerName==="name" && single.containerQuery==="","name only");
const f=negated.conditions;
ok(f===negated.conditions && Object.isFrozen(f) && f.length===1,"frozen list");
ok(f[0].name==="card" && f[0].query==="not (width)",negated.conditionText);
f[0].name="else"; f[0].query="(height)";
ok(negated.containerName==="card" && negated.containerQuery==="not (width)" && negated.conditionText==="card not (width)","isolated");
ok(multi.conditions.length===2 && !multi.containerName && !multi.containerQuery,"list");
ok(multi.conditions[0].name==="" && multi.conditions[1].name==="Box" && multi.conditions[1].query==="(height < 10em)",multi.conditionText);
s.replaceSync("@container style(--theme: a, b) {}");
ok(s.rules[0].conditions.length===1 && s.rules[0].containerQuery==="style(--theme: a, b)","nested comma");
s.replaceSync("@container "+Array(64).fill("a").join(",")+" {}");
ok(s.rules[0].conditions.length===64,"at cap");
for(const v of ["none (width)", "not", "b,", "a,,b", "a".repeat(257), Array(65).fill("a").join(",")])
    throws("SyntaxError",()=>s.insertRule("@container "+v+"{}"));
ok(s.rules.length===1,"atomic");
"##,
    );
}

#[test]
fn cssom_bulk_moves_keep_rule_identity_and_never_use_replaced_array_methods() {
    check(
        r##"
const s=new CSSStyleSheet();
s.replaceSync("a{--symbol:'😊'} b{} c{} d{} e{}");
const [a,b,c,d,e]=s.rules;
let calls=0;
const proto=Array.prototype, copy=proto.copyWithin;
proto.copyWithin=function(){calls++;throw Error("observable copy");};
try{
    s.insertRule("x{}",0);
    s.insertRule("y{}",2);
    s.insertRule("z{}",s.rules.length);
    ok(s.rules[1]===a && s.rules[3]===b && s.rules[4]===c && s.rules[5]===d && s.rules[6]===e,"insert");
    s.deleteRule(2);
    s.deleteRule(s.rules.length-1);
    s.deleteRule(0);
    ok(s.rules[0]===a && s.rules[1]===b && s.rules[2]===c && s.rules[3]===d && s.rules[4]===e,"remove");
    s.deleteRule(3);
    ok(s.rules[3]===e && d.parentStyleSheet===null,"middle");
    ok(calls===0,"private move");
}finally{proto.copyWithin=copy;}
ok(a.cssText.includes("😊"),"utf8");
"##,
    );
}

#[test]
fn cssom_font_face_descriptor_aliases_read_only_specified_values() {
    check(
        r##"
const s=new CSSStyleSheet();
s.replaceSync('@font-face{font-family:Test;src:url("font;1.woff");font-weight:500; font-weight:700; font-display:swap;} @font-face{}');
const [face,empty]=s.cssRules, f=face.style;
ok(f===face.style && f.src==='url("font;1.woff")' && f.fontFamily==="Test",f.cssText);
ok(f["font-family"]===f.fontFamily && f.fontWeight==="700" && f.fontDisplay==="swap","aliases");
ok("unicode-range" in empty.style && empty.style.unicodeRange==="","absent descriptor");
ok(f.src===f.getPropertyValue("SRC") && f.sizeAdjust==="" && f.unicodeRange===f["unicode-range"],"reader");
ok(!Reflect.set(f,"fontFamily","Other") && !Reflect.deleteProperty(f,"src"),"read only");
throws("NoModificationAllowedError",()=>f.removeProperty("src"));
s.deleteRule(0);
ok(!face.parentStyleSheet && f.fontFamily==="Test" && f.src===f.getPropertyValue("src"),"detached");
"##,
    );
}

#[test]
fn cssom_import_media_does_not_confuse_layer_functions_in_conditions() {
    check(
        r##"
const style=d.createElement("style");
style.textContent='@import "data:text/css," layer(a.b) supports((font-family: layer)) screen,print; @import url("a;b") supports((color:layer(red))); @import "no" layer() screen, print;';
d.body.append(style);
const list=style.sheet.cssRules, [a,b,c]=list;
ok(list.length===3 && a.layerName==="a.b" && a.styleSheet===null,"layer only at start");
ok(a.media===a.media && a.media instanceof MediaList && a.media.mediaText==="screen, print","media list");
ok(a.cssText==='@import url("data:text/css,") layer(a.b) supports((font-family: layer)) screen, print;',a.cssText);
ok(b.href==="a;b" && b.layerName===null && b.media.length===0,"nested layer");
ok(c.layerName===null && c.media.mediaText==="not all, print",c.cssText);
const before=style.textContent;
throws("NoModificationAllowedError",()=>a.media.appendMedium("all"));
ok(before===style.textContent && a.media.length===2,"read-only");
style.sheet.deleteRule(0);
ok(!a.parentStyleSheet && a.media[0]==="screen","detached");
"##,
    );
}

#[test]
fn nested_declarations_cssom() {
    check(
        r#"
const s=new CSSStyleSheet();
s.replaceSync('.a { color: red; & .b { color: blue } color: green; @media screen { --x: 1; --y: 2; & .c { top: 1px } --z: 3 } --w: 4 }');
ok(CSSStyleRule.__proto__===CSSGroupingRule,'CSSStyleRule is a CSSGroupingRule');
const o=s.cssRules[0];
ok(o.cssRules.length===4,'four child rules');
const [b,d,m,w]=o.cssRules;
ok(b instanceof CSSStyleRule&&b.selectorText==='& .b'&&b.cssText==='& .b { color: blue; }','nested style');
ok(d instanceof CSSNestedDeclarations&&d.parentRule===o&&d.cssText==='color: green;'&&d.style.color==='green','nested declarations');
ok(d.style.getPropertyValue('color')==='green'&&d.style.length===1,'style declaration');
ok(m instanceof CSSMediaRule&&m.cssRules.length===3,'nested media children');
ok(m.cssRules[0] instanceof CSSNestedDeclarations&&m.cssRules[0].cssText==='--x: 1; --y: 2;','media declarations');
ok(m.cssRules[1].selectorText==='& .c'&&m.cssRules[2].cssText==='--z: 3;','media nested');
ok(w instanceof CSSNestedDeclarations&&w.cssText==='--w: 4;','trailing declarations');
ok(o.cssText==='.a {\n  color: red;\n  & .b { color: blue; }\n  color: green;\n  @media screen {\n  --x: 1; --y: 2;\n  & .c { top: 1px; }\n  --z: 3;\n}\n  --w: 4;\n}','style rule serialization');
d.style.color='lime';
ok(d.cssText==='color: lime;'&&o.cssText.includes('color: lime;'),'edit nested declarations');
ok(o.style.cssText==='color: red;'&&o.style.color==='red','outer style only has its own declarations');
o.insertRule('z-index: 3;');
ok(o.cssRules.length===5&&o.cssRules[0] instanceof CSSNestedDeclarations&&o.cssRules[0].cssText==='z-index: 3;','insert declarations');
throws('SyntaxError',()=>o.insertRule('nothing-here-invalid: 2;'));
throws('SyntaxError',()=>o.insertRule(''));
throws('SyntaxError',()=>o.insertRule('% {}'));
ok(o.cssRules.length===5,'refused insertions change nothing');
const styleSet=new CSSStyleSheet();
styleSet.replaceSync('.a { & .b { } }');
styleSet.cssRules[0].style='width: 1px; & .x { color: red }';
ok(styleSet.cssRules[0].cssText==='.a {\n  width: 1px;\n  & .b { }\n}','style ignores nested rules');
const rel=new CSSStyleSheet();
rel.replaceSync('a { > b { color: red } c { color: blue } }');
ok(rel.cssRules[0].cssRules[0].cssText==='& > b { color: red; }','absolute relative selector');
ok(rel.cssRules[0].cssRules[1].cssText==='& c { color: blue; }','implied nesting selector');
const media=new CSSStyleSheet();
media.replaceSync('@media screen {}');
throws('SyntaxError',()=>media.cssRules[0].insertRule('width: 1px;'));
throws('SyntaxError',()=>media.insertRule('width: 1px;'));
const deep=new CSSStyleSheet();
let css='';
for(let i=0;i<16;i++)css+='a{';
for(let i=0;i<16;i++)css+='}';
deep.replaceSync(css);
let at=deep.cssRules[0];
for(let i=1;i<16;i++)at=at.cssRules[0];
ok(at instanceof CSSStyleRule,'16 nested style rules');
throws('QuotaExceededError',()=>at.insertRule('b{}'));
"#,
    );
}
