use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};
fn check(src: &str) {
    check_within(src, Limits::default());
}
fn check_within(src: &str, limits: Limits) {
    let src = src.to_owned();
    std::thread::Builder::new().stack_size(128<<20).spawn(move||{
        let d=lode_html::parse_document("<!doctype html><body><main><p id=a>one</p><p id=b>two</p></main>").document;
        let mut c=JsContext::new(limits);
        c.set_secure_context(true);
        c.attach_document(Rc::new(RefCell::new(d))).unwrap();
        let prelude="const d=document, m=d.querySelector('main'),a=m.firstChild,b=m.lastChild; function ok(v,k){if(!v)throw Error(k)} function throws(name,fn){try{fn()}catch(e){if(e.name===name)return;throw e;}throw Error('missing '+name)}";
        let code=format!("{prelude}\nglobalThis.result='pending'; (async()=>{{{src}}})().then(()=>result='ok',e=>result=e.name+' '+e.message);true");
        assert_eq!(c.eval(&code),Ok(Value::Bool(true)));
        assert_eq!(c.eval("result"),Ok(Value::String("ok".into())));
    }).unwrap().join().unwrap();
}
#[test]
fn web35_number_format_parts() {
    check(
        r###"
const f=new Intl.NumberFormat("en",{style:"currency",currency:"USD"});
const p=f.formatToParts(-1234.5);
ok(p.map(x=>x.type).join()==="minusSign,currency,integer,group,integer,decimal,fraction","types");
ok(p.map(x=>x.value).join("")===f.format(-1234.5),"roundtrip");
const pct=Intl.NumberFormat("en",{style:"percent"});
ok(pct.formatToParts(-0)[0].type==="minusSign"&&pct.formatToParts(.5)[1].type==="percentSign","percent");
ok(f.formatToParts(NaN)[1].type==="nan"&&f.formatToParts(Infinity)[1].type==="infinity","special");
throws("TypeError",()=>f.formatToParts.call({}));
"###,
    );
}

#[test]
fn regression_matrix_dictionaries() {
    check(
        r###"
let order="";
const input={get a(){order+="a";return 2},get m11(){order+="m";return 3},
    get is2D(){order+="i"},get m13(){order+="z"}};
throws("TypeError",()=>DOMMatrix.fromMatrix(input));
ok(order==="amiz",order);
throws("TypeError",()=>new DOMMatrix().multiply(4));
const matrix=DOMMatrixReadOnly.fromMatrix({e:7,m42:8,is2D:false});
ok(!matrix.is2D&&matrix.m41===7&&matrix.f===8,"aliases");
"###,
    );
}

#[test]
fn web35_datetime_format_parts() {
    check(
        r###"
const f=new Intl.DateTimeFormat("en",{dateStyle:"full",timeStyle:"long",timeZone:"UTC"});
const parts=f.formatToParts(0);
ok(parts.map(x=>x.value).join("")===f.format(0),"roundtrip");
const field=k=>parts.find(x=>x.type===k).value;
ok(field("weekday")==="Thursday"&&field("month")==="January"&&field("dayPeriod")==="AM"&&field("timeZoneName")==="UTC","fields");
const y=new Intl.DateTimeFormat("en",{year:"numeric",timeZone:"UTC"});
ok(y.formatToParts(0)[0].value==="1970","year");
throws("RangeError",()=>f.formatToParts(NaN));
throws("TypeError",()=>f.formatToParts.call({}));
"###,
    );
}

#[test]
fn created_documents_and_doctypes_are_inert() {
    check(
        r###"
 const I=d.implementation,x=I.createHTMLDocument("Hello!");
 ok(x.title==="Hello!"&&x.body&&x.doctype.name==="html"&&I.hasFeature()&&x!==d,"HTML");
 const dt=I.createDocumentType("page","p","s"),xml=I.createDocument(null,"page",dt);
 ok(xml.doctype===dt&&dt.publicId==="p"&&dt.systemId==="s"&&new Document().documentElement===null,"XML");
 ok(x.importNode(a,true).textContent==="one","import");
 let runs=0;d.addEventListener("foo",()=>runs++);d.open();d.dispatchEvent(new Event("foo"));d.close();x.open();x.close();
 const empty="<html><head></head><body></body></html>";
 ok(!runs&&d.documentElement.outerHTML===empty&&x.documentElement.outerHTML===empty&&x.readyState==="complete","open/close");
 x.write("<title>t</title><p>on");x.write("e<script>globalThis.ran=1</"+"script><p>two");x.close();
 ok(x.title==="t"&&x.querySelectorAll("p").length===2&&x.querySelector("p").firstChild.data==="one"&&!("ran" in globalThis),"write");
 throws("InvalidStateError",()=>xml.open());
"###,
    );
}
#[test]
fn web35_plural_ranges() {
    check(
        r###"
const p=new Intl.PluralRules("en",{maximumFractionDigits:0});
ok(p.select(1.25)==="one"&&p.selectRange(1,1)==="other","rounded");
ok(new Intl.PluralRules("en",{minimumFractionDigits:1}).select(1)==="other","decimal");
const categories=p.resolvedOptions().pluralCategories;
categories.length=0;ok(p.resolvedOptions().pluralCategories.join()==="one,other","independent");
throws("TypeError",()=>p.selectRange(1));
throws("RangeError",()=>p.selectRange(NaN,1));
"###,
    );
}

#[test]
fn move_preserves_live_selection_text_and_focus() {
    check(
        r###"
 const t=a.firstChild,r=d.createRange();r.setStart(t,1);r.setEnd(t,3);getSelection().addRange(r);
 const end=t.splitText(2);ok(t.wholeText==="one"&&r.endContainer===end,"split");
 a.normalize();ok(r.endOffset===3&&r.endContainer===t,"merge");
 b.moveBefore(a,null);ok(r.startContainer===t&&r.toString()==="ne","move");
 throws("HierarchyRequestError",()=>a.moveBefore(b,null));
 const input=d.createElement("input");m.append(input);input.focus({preventScroll:true});a.moveBefore(input,null);ok(d.activeElement===input,"focus");
 t.replaceData(0,1,"😃");ok(t.substringData(2,2)==="ne","UTF16");throws("IndexSizeError",()=>t.deleteData(99,1));
"###,
    );
}
#[test]
fn web35_point_conversion() {
    check(
        r###"
const mtx=new DOMMatrix().translate(4,8);
let order="";
const input={get x(){order+="x";return 3},get w(){order+="w";return null},get z(){order+="z";return 1},get y(){order+="y";return 2}};
const p=mtx.transformPoint(input);
ok(order==="wxyz"&&p.x===3&&p.y===2&&p.w===0,order);
ok(mtx.transformPoint({x:3}).x===7&&DOMPoint.fromPoint(null).w===1,"defaults");
throws("TypeError",()=>DOMPointReadOnly.fromPoint(3));
throws("TypeError",()=>new DOMQuad("point"));
"###,
    );
}

#[test]
fn text_control_modes_and_coalesced_selection() {
    check(
        r###"
 const t=d.createElement("textarea");m.append(t);t.value="abcd";
 let log="";t.onselect=()=>log+="s";t.onselectionchange=()=>log+="c";
 t.setSelectionRange(1,3,"backward");t.setRangeText("XY",1,3,"select");ok(t.value==="aXYd"&&t.selectionStart===1&&t.selectionEnd===3,"select");
 t.setRangeText("!",0,1,"end");ok(t.selectionStart===1&&t.selectionEnd===1,"end");
 t.setRangeText("xx",0,1,"preserve");ok(t.selectionEnd===2,"preserve");
 t.setRangeText("",1,2,"start");ok(t.selectionEnd===1,"start");await Promise.resolve();ok(log==="sc",log);
 t.enterKeyHint="GO";t.inputMode="weird";t.autocorrect=false;
 ok(t.enterKeyHint==="go"&&t.inputMode===""&&!t.autocorrect,"reflect");
 const n=d.createElement("input");n.type="number";throws("InvalidStateError",()=>n.setRangeText("x"));
"###,
    );
}
#[test]
fn web35_numeric_dimensions() {
    check(
        r###"
const rate=CSS.em(3).mul(CSS.px(2)).div(CSS.s(0)).type();
ok(rate.length===2&&rate.time===-1,"powers");
ok(Object.keys(CSS.cm(1).div(CSS.mm(2)).type()).length===0,"cancel");
ok(CSS.fr(2).type().flex===1&&CSS.percent(5).type().percent===1,"special");
ok(CSS.vw(5).add(CSS.px(2)).type().length===1,"relative");
throws("TypeError",()=>CSSNumericValue.prototype.type.call({}));
"###,
    );
}

#[test]
fn regression_decoder_snapshot() {
    check(
        r###"
const dec=new TextDecoder(), data=new Uint8Array([0,65,0]);
let reads=0;
const opts={get stream(){reads++;data[1]=0xac;dec.decode(new Uint8Array([0xe2,0x82]),{stream:true});return false}};
throws("TypeError",()=>dec.decode({},opts));
ok(reads===0,"brand first");
ok(dec.decode(new DataView(data.buffer,1,1),opts)==="€"&&reads===1,"snapshot");
"###,
    );
}

#[test]
fn web35_progress_event_init() {
    check(
        r###"
let order="";
const e=new ProgressEvent("progress",{get lengthComputable(){order+="c";return 1},
    get loaded(){order+="l";return "1.25"},get total(){order+="t";return 2}});
ok(order==="clt"&&e.lengthComputable&&e.loaded===1.25&&e.total===2,"dictionary");
ok(new ProgressEvent("load").loaded===0,"default");
for(const v of [NaN,Infinity,-Infinity]){
    throws("TypeError",()=>new ProgressEvent("progress",{loaded:v}));
    throws("TypeError",()=>new ProgressEvent("progress",{total:v}));
}
"###,
    );
}

#[test]
fn button_invokers_and_custom_commands() {
    check(
        r###"
 m.innerHTML='<form><button commandfor="p" command="show-popover">Show</button></form><div id=p popover></div>';
 const t=m.querySelector("button"),p=d.getElementById("p");let log="";
 p.oncommand=e=>{if(e.source===t&&e instanceof CommandEvent)log+=e.command;e.preventDefault()};
 t.click();ok(!p.matches(":popover-open")&&log==="show-popover","canceled "+log);
 t.command="--Custom";t.click();ok(log.endsWith("--Custom"),"custom");
 t.commandForElement=p;ok(t.commandForElement===p,"target");
"###,
    );
}
#[test]
fn web35_clipboard_presentation() {
    check(
        r###"
const data={"text/plain":"note"},opts={presentationStyle:"attachment"};
const x=new ClipboardItem(data,opts);opts.presentationStyle="inline";
ok(x.presentationStyle==="attachment"&&new ClipboardItem(data,opts).presentationStyle==="inline","snapshot");
ok(new ClipboardItem(data,null).presentationStyle==="unspecified","default");
throws("TypeError",()=>new ClipboardItem(data,{presentationStyle:null}));
throws("TypeError",()=>Reflect.get(ClipboardItem.prototype,"presentationStyle",{}));
throws("NotSupportedError",()=>new ClipboardItem({"text/html":"x"},opts));
"###,
    );
}

#[test]
fn regression_queue_strategies() {
    check(
        r###"
const C=CountQueuingStrategy,B=ByteLengthQueuingStrategy;
for(const K of [C,B])throws("TypeError",()=>new K({}));
const q=new B({highWaterMark:"4"}),c=new C({highWaterMark:0});
ok(!(q instanceof C)&&c.highWaterMark===0&&!Reflect.set(q,"highWaterMark",0),"slots");
throws("TypeError",()=>Object.getOwnPropertyDescriptor(B.prototype,"size").get.call(c));
const size=q.size;
ok(size===new B({highWaterMark:1}).size&&size(new Uint8Array(3))===3,"shared");
let controller;
new ReadableStream({start(x){controller=x;x.enqueue(new Uint8Array(3))}},q);
ok(controller.desiredSize===1,"pressure");
"###,
    );
}

#[test]
fn web35_cue_placement() {
    check(
        r###"
const c=new VTTCue(0,1,"x");
ok(c.line==="auto"&&c.snapToLines&&c.position==="auto"&&c.lineAlign==="start","defaults");
c.line=-2;c.position=37.5;c.positionAlign="line-right";
throws("IndexSizeError",()=>c.position=101);
throws("TypeError",()=>c.lineAlign="left");
ok(c.line===-2&&c.position===37.5&&c.positionAlign==="line-right","placement");
const el=d.createElement("track");
el.textContent="WEBVTT\n\n00:01.000 --> 00:02.000 line:25%,center position:40%,line-left\nabc\n\n00:03.000 --> 00:04.000 line:-1 position:150%\nx";
el.track.mode="hidden";
const list=el.track.cues,x=list[0];
ok(x.line===25&&!x.snapToLines&&x.lineAlign==="center","line");
ok(x.position===40&&x.positionAlign==="line-left","position");
ok(list[1].line===-1&&list[1].snapToLines&&list[1].position==="auto","ignored");
"###,
    );
}

#[test]
fn xpath_snapshot_iterator_and_predicates() {
    check(
        r###"
 const xp=new XPathEvaluator(),run=(s,t=0)=>d.evaluate(s,d,null,t,null);
 ok(run("count(//P)").numberValue===2,"count");
 ok(run("string(//p[@id='b'])").stringValue==="two","string");
 ok(run("boolean(//p[contains(.,'ne')])").booleanValue,"boolean");
 ok(run("//main/p[last()]",9).singleNodeValue===b,"last");
 const all=xp.createExpression("//p").evaluate(d,XPathResult.ORDERED_NODE_SNAPSHOT_TYPE);
 const it=run("//p");ok(it.iterateNext()===a,"iterator");
 a.remove();ok(it.invalidIteratorState&&all.snapshotLength===2&&all.snapshotItem(0)===a,"snapshot");
 throws("InvalidStateError",()=>it.iterateNext());
 throws("SyntaxError",()=>run("//*["));throws("QuotaExceededError",()=>run("a".repeat(4097)));
"###,
    );
}

/// A page of the size of a shop's: more nodes than a set could hold before.
#[test]
fn xpath_reads_a_large_document() {
    check_within(
        r###"
 const m=d.querySelector("main"),svg="http://www.w3.org/2000/svg";
 for(let i=0;i<1500;i++){
  const p=d.createElement("section"),s=d.createElement("span");
  p.className="r"+i%7;s.id="s"+i;s.textContent="t"+i;
  p.append(s,d.createElement("i"),d.createComment(i));m.append(p);
 }
 const v=d.createElementNS(svg,"svg");v.setAttribute("viewBox","0");m.append(v);
 const run=(s,n=d)=>{
  const r=d.evaluate(s,n,null,0,null);
  if(r.resultType===1)return r.numberValue;
  let out="",x,c=0;while(x=r.iterateNext())if(c++<3)out+=(x.id||x.name||x.localName||x.data)+" ";
  return c+" "+out;
 };
 for(const [path,want,from] of [
  ["//span","1500 s0 s1 s2 "],["//SPAN[1]","1500 s0 s1 s2 "],
  ["//section[@class='r3']/span","214 s3 s10 s17 "],["//section[last()]/span","1 s1499 "],
  ["(//span)[1000]","1 s999 "],["//section[2]/span","1 s1 "],["//section[count(i)][2]","0 "],
  ["//section[string-length(@class)=2][2]/span","1 s1 "],["//section[@CLASS='r1' and i]/span","215 s1 s8 s15 "],
  ["//span[contains(@id,'99') and not(@class)]","24 s99 s199 s299 "],["//*[@nope]","0 "],
  ["//*[@viewBox]","1 svg "],["//*[@viewbox]","0 "],["//span/@id","1500 id id id "],
  ["//span[@id='s1499']/preceding::i","1499 i i i "],["//span[@id='s1490']/following::span","9 s1491 s1492 s1493 "],
  ["//span[@id='s2']/following::span[1]|//span[@id='s0']","2 s0 s3 "],["//span[.='t7']/..//i","1 i "],
  ["//section[1]/comment()","1 0 "],["..","1 s1 ",0],["following::span[1]","1 s2 ",0],
  ["ancestor::main/section[1]/span","1 s0 ",0],["../i","0 ",0],
 ]){
  const n=from===0?d.getElementById("s1").getAttributeNode("id"):d;
  ok(run(path,n)===want,path+" "+run(path,n));
 }
 Function.prototype.attr="id";Array.prototype.attr="id";
 ok(run("//section[i]")==="1500 section section section ","own names");
"###,
        // The work is what is tested here, not its time: a debug build needs most of a second.
        Limits {
            deadline: Some(std::time::Duration::from_secs(30)),
            ..Limits::default()
        },
    );
}

#[test]
fn web35_stream_callbacks() {
    check(
        r###"
let calls=0;
const src={get pull(){calls++;return function(c){ok(this===src,"pull receiver");c.enqueue(7);c.close()}}};
const r=new ReadableStream(src);
ok(calls===1,"get pull before demand");
ok((await r.getReader().read()).value===7&&calls===1,"single lookup");
let seen=0;
const sink={write(n){ok(this===sink,"sink receiver");seen=n}};
const w=new WritableStream(sink).getWriter();sink.write=null;
await w.write(5);ok(seen===5,"write snapshot");
const tr={transform(n,c){ok(this===tr,"receiver");c.enqueue(n*2)}};
const t=new TransformStream(tr);tr.transform=null;
const pending=t.readable.getReader().read();
await t.writable.getWriter().write(2);
ok((await pending).value===4,"transform snapshot");
throws("TypeError",()=>new ReadableStream({cancel:1}));
throws("TypeError",()=>new WritableStream({close:false}));
throws("TypeError",()=>new TransformStream({flush:1}));
"###,
    );
}

#[test]
fn regression_pattern_inputs() {
    check(
        r###"
let order="";
const p=new URLPattern({pathname:"/:key"});
const input={get pathname(){order+="p";return "/one"},get baseURL(){order+="b";return "https://a.test/"}};
const hit=p.exec(input);
ok(order==="bp"&&hit.inputs[0]!==input&&hit.inputs[0].pathname==="/one"&&order==="bp","snapshot "+order);
throws("RangeError",()=>p.test({get hostname(){throw new RangeError()}}));
throws("TypeError",()=>p.exec({pathname:Symbol()}));
ok(!p.test("not an absolute URL"),"parse");
"###,
    );
}

#[test]
fn web35_drag_url_alias() {
    check(
        r###"
const t=new DataTransfer(),raw="# comment\r\n\nhttps://one.test/a#b\r\nhttps://two.test/";
t.setData("URL",raw);
ok(t.getData("Url")==="https://one.test/a#b","first URI");
ok(t.getData("text/uri-list")===raw,"raw data");
t.setData("text/uri-list","# only comments\n# two");
ok(t.getData("url")==="","empty");
t.setData("text",raw);
ok(t.getData("text")===raw,"plain text");
"###,
    );
}

#[test]
fn intl_uses_fixed_locale_and_utf16_breaks() {
    check(
        r###"
 ok(new Intl.NumberFormat().format(12345.25)==="12,345.25","decimal");
 ok(new Intl.DateTimeFormat("en-US",{timeZone:"UTC"}).format(0)==="1/1/1970","date");
 ok(new Intl.RelativeTimeFormat("en",{numeric:"auto"}).format(-1,"day")==="yesterday","relative");
 ok(new Intl.ListFormat().format(["a","b","c"])==="a, b, and c","list");
 ok(new Intl.Collator("en",{numeric:true}).compare("2","10")<0,"numeric");
 ok(new Intl.PluralRules("en",{type:"ordinal"}).select(23)==="few","ordinal");
 const g=new Intl.Segmenter().segment("e\u0301😀x");ok([...g].length===3&&g.containing(3).index===2,"graphemes");
"###,
    );
}
#[test]
fn regression_lock_options() {
    check(
        r###"
const locks=navigator.locks, failed=e=>e.name;
for(const opts of [{mode:null},{signal:false,steal:true},1])
    ok(await locks.request("x",opts,()=>0).catch(failed)==="TypeError","invalid options");
ok(await locks.request(Symbol(),()=>0).catch(failed)==="TypeError","symbol");
let order="";
const opts={get ifAvailable(){order+="i"},get mode(){order+="m";return "shared"},
    get signal(){order+="s"},get steal(){order+="t"}};
ok(await locks.request("x",opts,l=>l.mode)==="shared"&&order==="imst",order);
const fn=()=>0;fn.mode="shared";
ok(await locks.request("x",fn,l=>l.mode)==="shared","callable");
"###,
    );
}

#[test]
fn web35_media_rate_state() {
    check(
        r###"
const v=d.createElement("video"),audio=new Audio();
ok(v.playbackRate===1&&v.defaultPlaybackRate===1&&v.preservesPitch,"defaults");
let events=0;
v.addEventListener("ratechange",()=>++events);
v.playbackRate=1.5;v.playbackRate="1.5";v.defaultPlaybackRate=2;v.preservesPitch=0;
throws("TypeError",()=>v.playbackRate=Infinity);
ok(!events&&v.playbackRate===1.5&&v.defaultPlaybackRate===2&&!v.preservesPitch,"state");
await 0;
ok(events===2&&audio.playbackRate===1&&audio.preservesPitch&&v.paused,"events");
"###,
    );
}

#[test]
fn unsupported_media_and_inline_webvtt() {
    check(
        r###"
const v=d.createElement("video"),s=d.createElement("source");s.src="https://e.test/v";v.append(s);
const ev=[];for(const k of ["loadstart","error","emptied"])v.addEventListener(k,()=>{ev.push(k);v.load()});
v.load();v.load();
ok(ev.join()==="loadstart,error,emptied,loadstart,error",ev.join());
ok(v.networkState===3&&v.currentSrc===s.src&&v.error.code===4&&v.canPlayType("audio/mp3")==="","media");
await v.play().then(()=>ok(false,"play"),e=>ok(e.name==="NotSupportedError","play error"));
const t=d.createElement("track");t.src="data:text/vtt,"+encodeURIComponent("WEBVTT\n\none\n00:01.000 --> 00:01.500\nhello\nworld\n");
t.kind="captions";t.id="x";v.append(t);
ok(v.textTracks.getTrackById("x")===t.track&&t.readyState===2,"track");
const cue=t.track.cues.getCueById("one");ok(cue.text==="hello\nworld"&&cue.endTime===1.5,"vtt");
ok(v.addTextTrack("chapters").mode==="hidden"&&v.textTracks.length===2,"added");
t.src="https://e.test/track";ok(t.readyState===3,"no request");
t.src="data:text/vtt,"+"a".repeat(65537);throws("QuotaExceededError",()=>t.track);"###,
    );
}
#[test]
fn web35_transform_depth_defaults() {
    check(
        r###"
const x=CSS.px(3),y=CSS.px(4),z=CSS.px(9);
CSS.px=CSS.number=()=>{throw Error("unexpected factory")};
const t=new CSSTranslate(x,y),s=new CSSScale(2,3);
ok(t.is2D&&t.z instanceof CSSUnitValue&&t.z.value===0&&t.z.unit==="px","translate");
ok(s.is2D&&s.z instanceof CSSUnitValue&&s.z.value===1&&s.z.unit==="number","scale");
t.is2D=s.is2D=false;
ok(String(t)==="translate3d(3px, 4px, 0px)"&&String(s)==="scale3d(2, 3, 1)","serialize");
ok(new CSSTranslate(x,y,z).z===z,"explicit");
"###,
    );
}

#[test]
fn regression_cue_settings() {
    check(
        r###"
const c=new VTTCue(0,1,"abc");
ok(c.size===100&&c.align==="center"&&c.vertical==="","defaults");
c.align="start";c.size=0;c.vertical="rl";
throws("IndexSizeError",()=>c.size=101);
throws("TypeError",()=>c.align="middle");
ok(c.size===0&&c.align==="start"&&c.vertical==="rl","updates");
const el=d.createElement("track");
el.textContent="WEBVTT\n\n00:01.000 --> 00:02.000 size:42.5% align:end vertical:lr size:120%\nabc";
el.track.mode="hidden";
const parsed=el.track.cues[0];
ok(parsed.size===42.5&&parsed.vertical==="lr"&&parsed.align==="end","parsed");
"###,
    );
}

#[test]
fn web35_pattern_base_literals() {
    check(
        r###"
const base="https://test.example/a+b/*/:admin/file?q=one+two";
const p=new URLPattern(":id",base);
ok(p.exec("https://test.example/a+b/*/:admin/42").pathname.groups.id==="42","parameter");
ok(!p.test("https://test.example/a+b/anything/:admin/42"),"wildcard");
ok(!p.test("https://test.example/a+b/*/any/42"),"colon");
const exact=new URLPattern({baseURL:base,hash:"*"});
ok(exact.test(base+"#yes")&&!exact.test(base.replace("one+two","onetwo")),"query");
"###,
    );
}

#[test]
fn html_interface_reflection_matrix() {
    check(
        r###"
const table={
 Anchor:"a",Area:"area",Table:"table",TableCaption:"caption",TableSection:"thead tbody tfoot",TableRow:"tr",
 TableCell:"td th",OptGroup:"optgroup",DataList:"datalist",Image:"img",Track:"track",Source:"source",Time:"time",
 Data:"data",Progress:"progress",Meter:"meter",Unknown:"nonesuch",Audio:"audio",Video:"video",Script:"script",Canvas:"canvas",
 Details:"details",Dialog:"dialog",Style:"style",Link:"link",IFrame:"iframe",Input:"input",TextArea:"textarea",Select:"select",
 Option:"option",FieldSet:"fieldset",Output:"output",Object:"object",Button:"button",Form:"form",Template:"template"
};
const bool={input:"disabled multiple required",select:"disabled required multiple",textarea:"disabled required",option:"disabled defaultSelected",
 button:"disabled",optgroup:"disabled",video:"controls autoplay loop defaultMuted playsInline",audio:"controls autoplay loop defaultMuted",details:"open",dialog:"open",track:"default"};
const strings={time:"dateTime",data:"value",th:"abbr headers",td:"abbr headers",track:"label srclang",source:"sizes srcset media type",
 option:"label",optgroup:"label",select:"name",button:"name value formTarget",input:"name formTarget",textarea:"name",form:"name target",details:"name",img:"alt sizes srcset useMap"};
for(const [kind,tags] of Object.entries(table))for(const tag of tags.split(" ")){
 const n=d.createElement(tag);ok(n instanceof globalThis["HTML"+kind+"Element"],tag);
 for(const k of ("title id lang "+(strings[tag]??"")).trim().split(" ")){
    n[k]="one";ok(n.getAttribute(k.toLowerCase())==="one",tag+"."+k);n.setAttribute(k,"two");ok(n[k]==="two",tag+"."+k+" attr");
 }
 for(const k of ("inert autofocus "+(bool[tag]??"")).trim().split(" ")){
    const name=({defaultSelected:"selected",defaultMuted:"muted"})[k]??k.toLowerCase();
    n.setAttribute(name,"false");ok(n[k]===true,tag+"."+k);n[k]=false;ok(!n.hasAttribute(name),tag+"."+k+" false");
 }
}
for(const [tag,k,missing,bad,valid] of [["img","loading","eager","eager","lazy"],["img","decoding","auto","auto","async"],["img","fetchPriority","auto","auto","high"],["track","kind","subtitles","metadata","captions"],["th","scope","","","col"],["video","preload","metadata","metadata","none"],["input","inputMode","","","tel"],["button","formMethod","get","get","post"],["audio","crossOrigin",null,"anonymous","use-credentials"]]){
 const n=d.createElement(tag);ok(n[k]===missing,k+" missing");n[k]="bogus";ok(n[k]===bad,k+" invalid");n[k]=valid.toUpperCase();ok(n[k]===valid,k+" valid");
}
for(const [tag,k,max] of [["td","colSpan",1000],["th","rowSpan",65534],["select","size",999999],["img","width",999999]]){
 const n=d.createElement(tag);n.setAttribute(k,"-2");ok(n[k]>=0,k);n[k]=999999;ok(n[k]===max,k+" max");
}
for(const tag of ["img","video","audio","track","source"]){const n=d.createElement(tag);n.src="https://e.test/a/../b";ok(n.src==="https://e.test/b",tag+" URL")}
const p=d.createElement("progress"),meter=d.createElement("meter"),label=d.createElement("label");
ok(p.position===-1&&p.max===1,"indeterminate");p.max=4;p.value=9;ok(p.value===4&&p.position===1,"progress");
m.append(label,p,meter);p.id="p";meter.id="m";label.htmlFor="p";label.setAttribute("for","p");
ok(p.labels[0]===label,"progress label");label.setAttribute("for","m");ok(meter.labels[0]===label,"meter label");
"###,
    );
}
#[test]
fn web35_observer_margin_units() {
    check(
        r###"
const margin=rootMargin=>new IntersectionObserver(()=>{},{rootMargin}).rootMargin;
ok(margin("1IN 3pt -2pc 2.5e1%")==="96px 4px -32px 25%","units");
ok(margin(".5in 3E1px")==="48px 30px 48px 30px","repeat");
for(const invalid of ["1em","auto","2e307in",null])throws("SyntaxError",()=>margin(invalid));
"###,
    );
}

#[test]
fn regression_numeric_equality() {
    check(
        r###"
const v=CSS.px(5),x=new CSSMathSum(v,CSS.px(3)),y=new CSSMathSum(CSS.px(5),CSS.px(3));
ok(x.equals(y,x)&&!x.equals(new CSSMathSum(CSS.px(3),v)),"tree");
ok(CSS.number(3).equals(3)&&!CSS.px(96).equals(CSS.in(1)),"units");
v.value=6;ok(!x.equals(y)&&x.equals(),"mutation");
throws("TypeError",()=>CSSNumericValue.prototype.equals.call({}));
throws("TypeError",()=>v.equals(0,Symbol()));
"###,
    );
}

#[test]
fn web35_touch_init_conversion() {
    check(
        r###"
const p=new Touch({identifier:1,target:a});
let order="";
const e=new TouchEvent("touchstart",{get ctrlKey(){order+="c";return 1},
    get touches(){order+="t";return [p]},get changedTouches(){order+="d";return [p]},
    get targetTouches(){order+="a";return [p]}});
ok(order==="cdat"&&e.ctrlKey&&e.touches.item(0)===p,order);
ok(!new TouchEvent("touchend",null).touches.length,"null");
throws("TypeError",()=>e.touches.item());
throws("TypeError",()=>new TouchEvent("touchmove",{changedTouches:[{}],get touches(){throw Error("late")}}));
"###,
    );
}

#[test]
fn canvas_filters_shadows_conic_text_and_reset() {
    check(
        r###"
const c=d.createElement("canvas");c.width=32;c.height=32;
const g=c.getContext("2d"),px=(x,y)=>g.getImageData(x,y,1,1).data;
ok(!g.isContextLost()&&g.getContextAttributes().colorSpace==="srgb","state");
g.shadowOffsetX=10;g.shadowColor="blue";g.fillStyle="red";g.fillRect(1,1,6,6);
ok(px(12,2)[2]===255&&px(2,2)[0]===255,"shadow");
g.reset();ok(px(12,2)[3]===0&&g.shadowOffsetX===0,"clear");
g.filter="invert(100%)";g.filter="url(bad)";g.fillStyle="red";g.fillRect(1,1,6,6);
ok(px(2,2)[1]===255&&px(2,2)[0]===0,"invert");
g.filter="none";const gr=g.createConicGradient(0,16,16);
gr.addColorStop(0,"red");gr.addColorStop(.5,"red");gr.addColorStop(.5,"blue");gr.addColorStop(1,"blue");
g.fillStyle=gr;g.fillRect(0,0,32,32);ok(px(16,26)[0]===255&&px(16,5)[2]===255,"conic");
const colour=v=>{g.fillStyle="#123456";g.fillStyle=v;return g.fillStyle};
ok(colour("rgba(255, 99, 132, 0.5)")==="rgba(255, 99, 132, 0.5)"&&colour(" rgb( 1 2 3 ) ")==="#010203","spaces");
ok(colour("rgb(255 0 0 / 50%)")==="rgba(255, 0, 0, 0.5)"&&colour("hsl(120, 100%, 50%)")==="#00ff00","forms");
ok(colour("Red")==="#ff0000"&&colour({toString:()=>"blue"})==="#0000ff","strings");
ok(colour("rgb(1, 2")==="#010200"||colour("rgb(1, 2")==="#123456","open");
ok(colour("1px red")==="#123456"&&colour("")==="#123456","bad");
g.clearRect(0,0,32,32);g.fillStyle="rgba(0, 0, 255, 1)";g.fillRect(0,0,4,4);ok(px(1,1)[2]===255&&px(1,1)[3]===255,"drawn");
g.strokeStyle="rgb(0, 128, 0)";g.shadowColor="rgba(0, 0, 0, 0.2)";
ok(g.strokeStyle==="#008000"&&g.shadowColor==="rgba(0, 0, 0, 0.2)","others");
const spaced=g.createLinearGradient(0,0,32,0);spaced.addColorStop(0,"rgb(255, 0, 0)");spaced.addColorStop(1,"rgb(255, 0, 0)");
g.reset();g.fillStyle=spaced;g.fillRect(0,0,4,4);ok(px(1,1)[0]===255&&g.fillStyle===spaced,"stop");
g.reset();g.filter="drop-shadow(10px 0 0 rgb(0, 0, 255))";g.fillStyle="red";g.fillRect(1,1,6,6);ok(px(12,2)[2]===255,"filter");
g.reset();
const metrics=g.measureText("A B");g.letterSpacing="2px";g.wordSpacing="3px";
ok(metrics instanceof TextMetrics&&metrics.actualBoundingBoxAscent>0&&metrics.fontBoundingBoxDescent>0&&g.measureText("A B").width>metrics.width+8,"spacing");"###,
    );
}
#[test]
fn web35_text_stream_chunk_types() {
    check(
        r###"
async function invalid(stream,value){
    const reader=stream.readable.getReader(),writer=stream.writable.getWriter();
    const read=reader.read().catch(e=>e),write=writer.write(value).catch(e=>e);
    const reason=await write;
    ok(reason instanceof TypeError&&await read===reason,"shared failure");
}
await invalid(new TextEncoderStream(),Symbol("bad"));
await invalid(new TextDecoderStream(),undefined);
const t=new TextEncoderStream(),read=t.readable.getReader().read();
await t.writable.getWriter().write(42);
ok(new TextDecoder().decode((await read).value)==="42","coercion");
"###,
    );
}

#[test]
fn regression_screen_receivers() {
    check(
        r###"
throws("TypeError",()=>new Screen());
throws("TypeError",()=>new ScreenOrientation());
throws("TypeError",()=>Object.create(Screen.prototype).width);
const o=screen.orientation;
ok(o===screen.orientation&&screen instanceof Screen,"singleton");
throws("TypeError",()=>o.unlock.call({}));
ok(await o.lock("sideways").catch(e=>e.name)==="TypeError","enum");
ok(await o.lock("natural").catch(e=>e.name)==="NotSupportedError","host");
"###,
    );
}

#[test]
fn web35_relative_time_parts() {
    check(
        r###"
const f=new Intl.RelativeTimeFormat("en"),parts=f.formatToParts(-1234.5,"days");
ok(parts.map(x=>x.type).join()==="integer,group,integer,decimal,fraction,literal","types");
ok(parts[4].unit==="day"&&!("unit" in parts[5]),"units");
ok(parts.map(x=>x.value).join("")===f.format(-1234.5,"day"),"roundtrip");
ok(f.formatToParts(-0,"years")[1].value===" years ago","past");
const today=new Intl.RelativeTimeFormat("en",{numeric:"auto"}).formatToParts(0,"day");
ok(today.length===1&&today[0].value==="today"&&today[0].type==="literal","auto");
throws("RangeError",()=>f.formatToParts(Infinity,"month"));
throws("TypeError",()=>f.formatToParts.call({},1,"day"));
"###,
    );
}

#[test]
fn sanitizer_cleans_before_import_and_after_html_recovery() {
    check(
        r###"
const s=new Sanitizer({replaceWithChildrenElements:["aside"],removeElements:["i"],dataAttributes:true,comments:true});
m.setHTML("<aside><b data-ok='1' onclick='void 0'>yes</b><i>x</i></aside><!--ok-->",{sanitizer:s});
ok(m.firstChild.localName==="b"&&m.firstChild.dataset.ok==="1"&&m.textContent==="yes"&&m.lastChild.nodeType===8,"config");
for(const html of ["<script>ignored</script><img onerror=ignored>","<a href='Jav&#9;ascript:void(0)'>x</a>",
    "<math><mtext><table><mglyph><style><!--</style><img title='--><img onerror=ignored>'>",
    "<svg><foreignObject><p><style><!--</style><img onload=ignored>","<noscript><p title='</noscript><img onerror=ignored>'>",
    "<template><iframe srcdoc='test'></iframe></template>","<form><button formaction='javascript:void(0)'>x</button></form>"]){
 const copy=Document.parseHTML(html,{sanitizer:{dataAttributes:true}});
 const round=Document.parseHTMLUnsafe(''); for(const item of [copy.body.innerHTML,html]){
    m.setHTML(item);round.body.innerHTML=m.innerHTML;
    ok(!round.querySelector("script,iframe,style,svg,math,[onerror],[onload],[onclick],[formaction],[href]"),m.innerHTML);
 }
}
m.setHTML("<u title='x' id='a'>ok</u><b>no</b>",{sanitizer:{elements:["u"],attributes:["title"]}});
ok(m.innerHTML==='<u title="x">ok</u>',m.innerHTML);
throws("QuotaExceededError",()=>new Sanitizer({elements:Array(257).fill("a")}));
throws("QuotaExceededError",()=>m.setHTML("a".repeat(1024).repeat(4096)+"a"));"###,
    );
}
#[test]
fn web35_hit_test_coordinates() {
    check(
        r###"
for(const name of ["elementFromPoint","elementsFromPoint"]){
    let seen="";
    const x={valueOf(){seen+="x";return "1"}},y={valueOf(){seen+="y";return 2}};
    throws("TypeError",()=>d[name](x));
    throws("TypeError",()=>d[name](Infinity,y));
    throws("TypeError",()=>d[name](0,NaN));
    throws("TypeError",()=>d[name](0,1e100));
    ok(!seen,"early rejection");
    // This context has no layout host. Valid coordinates reach that check.
    throws("InvalidStateError",()=>d[name](x,y));
    ok(seen==="xy","coordinate order");
}
"###,
    );
}

#[test]
fn regression_media_ranges() {
    check(
        r###"
for(const tag of ["audio","video"]){
    const e=d.createElement(tag);
    ok(Number.isNaN(e.duration)&&!e.seeking,"idle");
    for(const k of ["played","buffered","seekable"]){
        const r=e[k];
        ok(r instanceof TimeRanges&&r.length===0&&r!==e[k],k);
        throws("IndexSizeError",()=>r.start(0));
        throws("IndexSizeError",()=>r.end(-1));
        throws("TypeError",()=>r.start());
        throws("TypeError",()=>r.end.call({},0));
    }
}
throws("TypeError",()=>new TimeRanges());
"###,
    );
}

#[test]
fn web35_selection_operations() {
    check(
        r###"
const s=getSelection(),text=a.firstChild;
ok(s.direction==="none","empty");
s.selectAllChildren(m);
ok(s.anchorNode===m&&s.anchorOffset===0&&s.focusOffset===2&&s.direction==="forward","children");
s.selectAllChildren(d.createElement("aside"));
ok(s.anchorNode===m,"detached");
throws("InvalidNodeTypeError",()=>s.selectAllChildren(d.doctype));
s.setBaseAndExtent(text,3,text,1);
ok(s.direction==="backward","backward");
s.deleteFromDocument();
ok(a.textContent==="o"&&s.isCollapsed&&s.direction==="none","delete");
s.setPosition(text,0);
ok(s.focusOffset===0&&s.focusNode===text,"caret");
s.setPosition(null);s.deleteFromDocument();
ok(!s.rangeCount,"clear");
"###,
    );
}

#[test]
fn registrations_share_the_css_parser() {
    check(
        r###"
const sheet=new CSSStyleSheet();sheet.insertRule('@property --base {syntax:"<length>";inherits:false;initial-value:5px;}');
const r=sheet.cssRules[0];ok(r instanceof CSSPropertyRule&&r.name==="--base"&&r.syntax==="<length>"&&!r.inherits&&r.initialValue==="5px","property descriptors");
const spec={name:"--weight",syntax:"<number>",inherits:true,initialValue:"2"};CSS.registerProperty(spec);
throws("InvalidModificationError",()=>CSS.registerProperty(spec));
throws("SyntaxError",()=>CSS.registerProperty({...spec,name:"--bad",initialValue:"red"}));
CSS.registerProperty({name:"--noinit",syntax:"<length>",inherits:false});
throws("InvalidModificationError",()=>CSS.registerProperty({name:"--noinit",syntax:"<color>",inherits:false}));
CSS.registerProperty({name:"--urlnone",syntax:"<url>",inherits:false});
CSS.registerProperty({name:"--imginit",syntax:"<image>",inherits:false});
throws("SyntaxError",()=>CSS.registerProperty({name:"--badmissing",syntax:"<foo>",inherits:false}));
throws("SyntaxError",()=>sheet.insertRule('@property --bad {syntax:"<length>";inherits:true;initial-value:1em}'));"###,
    );
}
#[test]
fn regression_list_format_parts() {
    check(
        r###"
const l=new Intl.ListFormat("en",{type:"disjunction"});
const values=["a","","a"], p=l.formatToParts(values);
ok(p.map(x=>x.type).join()==="element,literal,element,literal,element","parts");
ok(p.map(x=>x.value).join("")===l.format(values)&&p[3].value===", or ","separator");
ok(!l.formatToParts().length,"empty");
let closed=false;
function* bad(){try{yield 1}finally{closed=true}}
throws("TypeError",()=>l.formatToParts(bad()));
ok(closed,"closed");
throws("RangeError",()=>l.formatToParts(["x".repeat(65535),"y"]));
"###,
    );
}

#[test]
fn web36_font_load_event_list() {
    check(
        r###"
const event=fontfaces=>new FontFaceSetLoadEvent("loadingdone",{fontfaces});
let closed=false;
function* invalid(){try{yield Object.create(FontFace.prototype)}finally{closed=true}}
throws("TypeError",()=>event(invalid()));
ok(closed,"iterator close");
throws("TypeError",()=>event({length:0}));
throws("TypeError",()=>event(null));
const result=new FontFaceSetLoadEvent("loading",null);
ok(!result.fontfaces.length&&Object.isFrozen(result.fontfaces),"empty frozen sequence");
"###,
    );
}

#[test]
fn typed_property_maps_and_transform_values() {
    check(
        r###"
const parsed=CSSStyleValue.parse("transform","translate(12px, 3px) scale(2)");
ok(parsed instanceof CSSTransformValue&&parsed.length===2&&parsed.toMatrix().e===12&&parsed.toMatrix().a===2,"transform");
ok(new CSSTransformValue([new CSSTranslate(CSS.px(7),CSS.px(2))]).toMatrix().e===7,"translate");
const img=CSSStyleValue.parse("background-image","url(a.png)");ok(img instanceof CSSImageValue&&img instanceof CSSStyleValue,"image");
const map=a.attributeStyleMap;map.set("--note",new CSSUnparsedValue(["hello"," world"]));ok(map.get("--note") instanceof CSSUnparsedValue,"unparsed");
map.set("font-family","sans-serif");map.append("font-family","serif");ok(map.getAll("font-family").length===2,"append");
map.delete("font-family");ok(!map.has("font-family"),"delete");map.clear();ok(!map.size,"clear");
ok(CSS.in(1).add(CSS.px(4)).toSum("px").values[0].value===100,"sum");"###,
    );
}
#[test]
fn typed_references_to_variables_keep_their_name_and_fallback() {
    check(
        r###"
const list=CSSStyleValue.parse("--x","a var(--one, 1px) b");
ok(list instanceof CSSUnparsedValue&&list.length===3,"parts");
const ref=list[1];
ok(ref instanceof CSSVariableReferenceValue&&ref.variable==="--one","reference");
ok(ref.fallback instanceof CSSUnparsedValue&&ref.fallback.length===1,"fallback");
ref.variable="--two";ok(ref.variable==="--two","rename");
throws("TypeError",()=>{ref.variable="two"});
throws("TypeError",()=>new CSSVariableReferenceValue("two"));
ok(new CSSVariableReferenceValue("--a").fallback===null,"no fallback");
const value=new CSSUnparsedValue(["1px ",new CSSVariableReferenceValue("--b",new CSSUnparsedValue(["2px"]))]);
a.attributeStyleMap.set("margin",value);
ok(a.style.margin.replace(/\s/g,"")==="1pxvar(--b,2px)",a.style.margin);
"###,
    );
}
#[test]
fn a_rule_has_a_map_of_its_declarations() {
    check(
        r###"
const style=d.createElement("style");style.textContent="p { width: 10px; color: red }";d.head.append(style);
const rule=style.sheet.cssRules[0],map=rule.styleMap;
ok(map instanceof StylePropertyMap&&map===rule.styleMap,"same map");
ok(map.get("width").value===10&&map.has("color")&&map.size===2,"read");
map.set("width",CSS.px(20));ok(rule.style.width==="20px","write");
map.delete("color");ok(rule.style.color===""&&map.size===1,"delete");
throws("TypeError",()=>Object.getOwnPropertyDescriptor(CSSStyleRule.prototype,"styleMap").get.call({}));
"###,
    );
}
#[test]
fn members_are_on_the_prototypes_and_ask_who_calls() {
    check(
        r###"
const own=o=>Object.getOwnPropertyNames(o).join();
const cases=[
    [new CompositionEvent("x",{data:"d"}),CompositionEvent,"data","d"],
    [new SubmitEvent("submit"),SubmitEvent,"submitter",null],
    [new CloseEvent("close",{code:7}),CloseEvent,"code",7],
    [new StorageEvent("storage",{key:"k"}),StorageEvent,"key","k"],
    [new PopStateEvent("popstate",{state:3}),PopStateEvent,"state",3],
    [new HashChangeEvent("hashchange",{oldURL:"o"}),HashChangeEvent,"oldURL","o"],
    [new ImageData(2,1),ImageData,"width",2],
    [new DOMQuad({x:4}),DOMQuad,"p1",undefined],
    [navigator,Navigator,"permissions",undefined],
    [navigator,Navigator,"userAgent",navigator.userAgent],
    [crypto,Crypto,"subtle",crypto.subtle],
    [d,Document,"fonts",d.fonts],
    [d,Document,"fullscreenElement",null],
    [a,HTMLElement,"style",a.style],
    [a,HTMLElement,"attributeStyleMap",a.attributeStyleMap],
    [new TransformStream(),TransformStream,"readable",undefined],
    [new CompressionStream("gzip"),CompressionStream,"writable",undefined],
];
for(const [o,C,k,value] of cases){
    ok(!Object.hasOwn(o,k),"own "+C.name+"."+k+": "+own(o));
    // The first read installs a binding that waits for it.
    ok(value===undefined?o[k]!==undefined:o[k]===value,"value of "+C.name+"."+k);
    const desc=Object.getOwnPropertyDescriptor(C.prototype,k);
    ok(desc&&desc.enumerable&&desc.configurable&&desc.get.name==="get "+k,C.name+"."+k);
    throws("TypeError",()=>desc.get.call({}));
    throws("TypeError",()=>C.prototype[k]);
}
ok(!("style" in Element.prototype)&&!Object.hasOwn(HTMLElement.prototype,"onfullscreenchange"),"element");
const other=d.implementation.createHTMLDocument("");
ok(other.fullscreenElement===null&&other.fullscreenEnabled===false,"another document");
ok(!(new OffscreenCanvas(1,1).getContext("2d") instanceof CanvasRenderingContext2D),"offscreen context");
"###,
    );
}
#[test]
fn mutation_records_read_their_values_through_getters() {
    check(
        r###"
const watch=new MutationObserver(()=>{});watch.observe(a,{attributes:true,attributeOldValue:true});
a.setAttribute("title","1");a.setAttribute("title","2");
const [first,second]=watch.takeRecords();
ok(first instanceof MutationRecord&&!Object.getOwnPropertyNames(first).length,"own");
ok(first.type==="attributes"&&first.target===a&&first.attributeName==="title"&&first.oldValue===null,"first");
ok(second.oldValue==="1"&&second.addedNodes.length===0&&second.nextSibling===null,"second");
throws("TypeError",()=>MutationRecord.prototype.type);
"###,
    );
}
#[test]
fn web36_gamepad_event_brand() {
    check(
        r###"
for(const gamepad of [undefined,null,{},Object.create(Gamepad.prototype)])
    throws("TypeError",()=>new GamepadEvent("gamepadconnected",{gamepad}));
let read=0;
throws("TypeError",()=>new GamepadEvent("x",{get gamepad(){read++;return {}}}));
ok(read===1,"read once");
throws("TypeError",()=>Reflect.get(GamepadEvent.prototype,"gamepad",{}));
"###,
    );
}

#[test]
fn regression_rel_supports() {
    check(
        r###"
for(const tag of ["a","area"]){
    const link=d.createElement(tag),list=link.relList;
    ok(list.supports("noOpEnEr")&&list.supports("noreferrer")&&!list.supports("stylesheet"),tag);
    ok(!link.hasAttribute("rel"),"read only");
}
const list=d.createElement("link").relList;
ok(list.supports("STYLESHEET")&&list.supports("modulepreload")&&!list.supports("noopener"),"resource");
throws("TypeError",()=>list.supports());
throws("TypeError",()=>a.classList.supports("active"));
"###,
    );
}

#[test]
fn web36_idb_version_event() {
    check(
        r###"
let order="";
const e=new IDBVersionChangeEvent("versionchange",{
    get oldVersion(){order+="o";return "4.9"},get newVersion(){order+="n";return 7.1}});
ok(order==="no"&&e.oldVersion===4&&e.newVersion===7,"conversion");
const empty=new IDBVersionChangeEvent("x",null);
ok(empty.oldVersion===0&&empty.newVersion===null,"defaults");
const wrap=new IDBVersionChangeEvent("x",{oldVersion:2**64,newVersion:Infinity});
ok(wrap.oldVersion===0&&wrap.newVersion===0,"wrap");
throws("TypeError",()=>new IDBVersionChangeEvent("x",{newVersion:1n}));
"###,
    );
}

#[test]
fn aria_references_are_scoped_and_notifications_bounded() {
    check(
        r###"
a.ariaControlsElements=[b];ok(a.ariaControlsElements[0]===b,"scope");b.remove();ok(!a.ariaControlsElements.length,"disconnected");
m.append(b);ok(a.ariaControlsElements[0]===b,"reconnected");a.setAttribute("aria-controls","b");ok(a.ariaControlsElements[0]===b,"id");
class Note extends HTMLElement{constructor(){super();this.i=this.attachInternals()}}customElements.define("x-note",Note);
const note=d.createElement("x-note");m.append(note);note.i.ariaLabel="default";note.i.ariaLabelledByElements=[b];note.ariaLabel="label";
ok(note.i.ariaLabel==="default"&&note.i.ariaLabelledByElements[0]===b&&note.ariaLabel==="label","defaults");
d.ariaNotify("done");a.ariaNotify("hello",{priority:"high"});
throws("QuotaExceededError",()=>d.ariaNotify("x".repeat(1025)));
ok(navigator.getGamepads().length===0,"no host");"###,
    );
}
#[test]
fn regression_typed_list_iteration() {
    check(
        r###"
const u=new CSSUnparsedValue(["1","px"]);
ok(String(u)==="1/**/px","token boundary");
const seen=[],receiver={};
u.forEach(function(value,i,list){ok(this===receiver&&list===u,"callback");seen.push(i+value)},receiver);
ok(seen.join()==="01,1px","order");
throws("TypeError",()=>u.forEach(null));
const t=new CSSTransformValue([new CSSScale(2,2)]);
let member;t.forEach(x=>member=x);
ok(member===t[0],"transform");
"###,
    );
}

#[test]
fn web36_rejection_event_init() {
    check(
        r###"
for(const promise of [true,1,"p",Symbol(),null,undefined]){
    throws("TypeError",()=>new PromiseRejectionEvent("x",{promise,get reason(){throw Error("late")}}));
}
const obj={get then(){throw Error("unexpected assimilation")}};
const e=new PromiseRejectionEvent("x",{promise:obj,reason:a});
ok(e.promise===obj&&e.reason===a,"object identity");
"###,
    );
}

#[test]
fn xpath_expanded_names_attributes_functions_and_order() {
    check(
        r###"
 const xml=new DOMParser().parseFromString('<root xmlns:x="urn:example"><?alpha v?><?beta t?><item/><x:item first="a" x:second="b"/></root>',"application/xml");
 const root=xml.documentElement,resolve=xml.createNSResolver(root),get=(q,t=0)=>xml.evaluate(q,xml,resolve,t);
 ok(get("name(//processing-instruction('beta'))").stringValue==="beta","processing instruction target");
 ok(get("count(//item)").numberValue===1&&get("count(//x:item)").numberValue===1,"expanded names");
 ok(get("count(//x:*)").numberValue===1&&get("count(//@*)").numberValue===2,"wildcards");
 ok(get("string(//@x:second)").stringValue==="b"&&get("local-name(//@x:second)").stringValue==="second","attribute lookup");
 ok(get("namespace-uri(//@x:second)").stringValue==="urn:example","attribute namespace");
 const attrs=get("//@x:second|//@first",7);ok(attrs.snapshotItem(0).name==="first"&&attrs.snapshotItem(1).name==="x:second","attribute order");
 ok(xml.evaluate("count(//x:item)",xml,xml.createNSResolver(xml)).numberValue===1,"document resolver");
 throws("NamespaceError",()=>get("//unknown:item"));throws("SyntaxError",()=>xml.createExpression("unknown()"));
 throws("SyntaxError",()=>xml.createExpression("count()"));
 ok(Number.isNaN(get("number('0x10')").numberValue),"decimal syntax");
 ok(d.evaluate("count(id('b a a'))",d).numberValue===2,"multiple IDs");
 ok(d.evaluate("string-length('😀')",d).numberValue===1,"Unicode scalar");
 ok(d.evaluate("substring('😀🧭x',2,1)",d).stringValue==="🧭","scalar substring");
 ok(d.evaluate("translate('😀aa','😀a','b')",d).stringValue==="b","scalar translation");
"###,
    );
}

#[test]
fn web36_table_span_parsing() {
    check(
        r###"
const cell=d.createElement("th");
cell.setAttribute("rowspan","\u00a012");
cell.setAttribute("colspan","\v9");
ok(cell.rowSpan===1&&cell.colSpan===1,"non-HTML whitespace");
cell.setAttribute("rowspan"," \t+0x");
cell.setAttribute("colspan","\n+1234px");
ok(cell.rowSpan===0&&cell.colSpan===1000,"prefixes");
cell.setAttribute("rowspan","-12");
ok(cell.rowSpan===1,"negative");
"###,
    );
}

#[test]
fn regression_observer_thresholds() {
    check(
        r###"
const thresholds=threshold=>new IntersectionObserver(()=>{},{threshold}).thresholds;
const a1=thresholds(new Float64Array([1,.25,.25,0]));
ok(Object.isFrozen(a1)&&a1.join()==="0,0.25,0.25,1","sorted");
ok(thresholds(new Set()).join()==="0"&&thresholds(".5")[0]===.5,"default");
let closed=false;
function* many(){try{for(let i=0;i<257;i++)yield .5}finally{closed=true}}
throws("QuotaExceededError",()=>thresholds(many()));
ok(closed,"closed");
throws("TypeError",()=>thresholds([1n]));
"###,
    );
}

#[test]
fn web36_geolocation_options() {
    check(
        r###"
const g=navigator.geolocation;
let order="";
const opts={get enableHighAccuracy(){order+="h"},get maximumAge(){order+="a";return 1.5},
    get timeout(){order+="t";return 0}};
throws("TypeError",()=>g.watchPosition(()=>{},1,opts));
throws("TypeError",()=>g.getCurrentPosition(()=>{},null,42));
ok(!order,"no conversion on invalid callback");
const id=g.watchPosition(()=>{},null,opts);
g.clearWatch(id);
ok(order==="hat","dictionary order");
const denied=await new Promise(resolve=>g.getCurrentPosition(()=>resolve(false),e=>resolve(e.code===1)));
ok(denied,"still denied");
"###,
    );
}

#[test]
fn xpath_xml_whitespace_infinities_and_attribute_context_axes() {
    check(
        r###"
 const q=(s,n=d)=>d.evaluate(s,n);
 ok(q("number(1 div 0)").numberValue===Infinity,"positive infinity");
 ok(q("number(-1 div 0)").numberValue===-Infinity,"negative infinity");
 ok(q("1 div 0 > 2").booleanValue,"numeric comparison");
 ok(q("1 div 0 + 2").numberValue===Infinity,"numeric addition");
 ok(q("normalize-space('  \u00a0 b  c \t ')").stringValue==="\u00a0 b c","preserve NBSP");
 ok(Number.isNaN(q("number('\u00a01')").numberValue),"XPath whitespace");
 ok(q("number(' \t -1.5 \n')").numberValue===-1.5,"decimal");
 const id=d.evaluate("//main/*[1]/@id",d,null,9).singleNodeValue;
 ok(q("string(following::text()[1])",id).stringValue==="one","attribute before children");
 ok(q("count(preceding::main)",id).numberValue===0,"ancestor excluded");
 ok(q("count(parent::*)",id).numberValue===1,"attribute parent");
 ok(q("count(ancestor::main)",id).numberValue===1,"attribute ancestor");
 ok(q("count(child::node())",id).numberValue===0,"attribute children");
 const it=q("//main/*[1]/@*",id);a.title="changed";
 ok(it.invalidIteratorState,"attribute iterator revision");
 throws("InvalidStateError",()=>it.iterateNext());
"###,
    );
}

#[test]
fn web36_css_namespace_arguments() {
    check(
        r###"
for(const fn of [CSS.escape,CSS.supports]){
    throws("TypeError",()=>fn());
    throws("TypeError",()=>fn(Symbol()));
}
throws("TypeError",()=>CSS.supports("color",Symbol()));
let order="";
ok(CSS.supports({toString(){order+="p";return "color"}},{toString(){order+="v";return "red"}}),"pair");
ok(order==="pv"&&CSS.escape(undefined)==="undefined","text");
throws("QuotaExceededError",()=>CSS.escape("a".repeat(16385)));
"###,
    );
}

#[test]
fn regression_speech_event_init() {
    check(
        r###"
const u=new SpeechSynthesisUtterance("hi"), E=SpeechSynthesisEvent, F=SpeechSynthesisErrorEvent;
const e=new F("error",{utterance:u,error:"network",charIndex:-1,name:null});
ok(e instanceof E&&e.utterance===u&&e.error==="network"&&e.name==="null"&&e.charIndex===4294967295,"fields");
throws("TypeError",()=>new E("start",{utterance:{}}));
throws("TypeError",()=>new E("start",{utterance:u,elapsedTime:NaN}));
throws("TypeError",()=>new F("error",{utterance:u,error:"unknown"}));
"###,
    );
}

#[test]
fn web36_inline_style_indices() {
    check(
        r###"
const s=a.style;
s.cssText="color:red; --test: 3";
ok(Object.keys(s).join()==="0,1"&&0 in s&&!(2 in s),"keys");
const desc=Object.getOwnPropertyDescriptor(s,"1");
ok(desc.value===s.item(1)&&desc.enumerable&&!desc.writable,"descriptor");
ok(!Reflect.defineProperty(s,"0",{value:"bad"})&&!Reflect.deleteProperty(s,"0"),"read only");
const sym=Symbol();Object.defineProperty(s,sym,{value:7});
a.setAttribute("style","width: 2px");
ok(s[0]==="width"&&!(1 in s)&&s[sym]===7&&Reflect.ownKeys(s)[1]===sym,"live");
"###,
    );
}

#[test]
fn xpath_result_kinds_and_resolver_callbacks() {
    check(
        r###"
 const expr=d.createExpression("//main/p"), t=XPathResult;
 const result=expr.evaluate(d,t.ANY_TYPE);
 ok(result.resultType===4 && result.iterateNext()===a,"any");
 for(const type of [4,5,6,7,8,9]){
     const r=expr.evaluate(d,type,null);
     ok(r.resultType===type,"kind "+type);
     if(type<=5){
         ok(r.iterateNext()===a&&r.iterateNext()===b&&r.iterateNext()===null,"iter "+type);
         throws("TypeError",()=>r.snapshotItem(0));
     }else if(type<=7){
         ok(r.snapshotLength===2&&r.snapshotItem(0)===a&&r.snapshotItem(2)===null,"snap "+type);
         throws("TypeError",()=>r.iterateNext());
     }else ok(r.singleNodeValue===a,"single "+type);
 }
 ok(expr.evaluate(d,t.STRING_TYPE).stringValue==="one","string");
 ok(expr.evaluate(d,t.BOOLEAN_TYPE).booleanValue,"boolean");
 ok(Number.isNaN(expr.evaluate(d,t.NUMBER_TYPE).numberValue),"number");
 const xml=new DOMParser().parseFromString('<n:root xmlns:n="urn:t"/>',"application/xml");
 let calls=0;
 const resolve=name=>{calls++;ok(name==="q","prefix");return "urn:t"};
 Object.defineProperty(resolve,"nodeType",{get(){throw Error("unexpected read")}});
 const q=d.createExpression("//q:root",resolve);
 ok(q.evaluate(xml,9).singleNodeValue===xml.documentElement&&calls===1,"resolver");
"###,
    );
}

#[test]
fn web36_notification_data() {
    check(
        r###"
const input={items:["before"]};input.self=input;
const n=new Notification("test",{data:input});
input.items[0]="after";
ok(n.data!==input&&n.data.self===n.data&&n.data.items[0]==="before","snapshot");
ok(new Notification("other",null).data===null,"null options");
throws("DataCloneError",()=>new Notification("bad",{data:()=>{}}));
throws("TypeError",()=>new Notification());
ok(Notification.permission==="denied","denial");
"###,
    );
}

#[test]
fn regression_touch_init() {
    check(
        r###"
let order="";
const p=new Touch({get target(){order+="t";return a},get identifier(){order+="i";return null},
    get clientX(){order+="x";return 1.25}});
ok(p.identifier===0&&p.clientX===1.25&&order==="xit",order);
throws("TypeError",()=>new Touch({identifier:1,target:{}}));
throws("TypeError",()=>new Touch({target:a}));
for(const k of ["clientY","radiusX","rotationAngle","force"])
    throws("TypeError",()=>new Touch({identifier:1,target:d,[k]:Infinity}));
"###,
    );
}

#[test]
fn web36_canvas_matrix_aliases() {
    check(
        r###"
const g=d.createElement("canvas").getContext("2d");
g.setTransform({e:4});
let order="";
throws("TypeError",()=>g.setTransform({get a(){order+="a";return 1},
    get m11(){order+="x";return 2},get m42(){order+="y"}}));
ok(order==="axy"&&g.getTransform().e===4,"validate before changing state");
g.setTransform({a:null,m22:2});
ok(g.getTransform().a===0&&g.getTransform().d===2,"null");
g.setTransform({a:NaN,m11:NaN});
ok(g.getTransform().d===2,"nonfinite ignored");
throws("TypeError",()=>new Path2D().addPath(new Path2D(),{e:3,m41:0}));
"###,
    );
}

#[test]
fn text_tracks_and_cues_stay_live_across_edits_without_a_clock() {
    check(
        r###"
 const v=d.createElement('video'),list=v.textTracks,el=d.createElement('track');
 ok(list.length===0,"empty");v.append(el);
 const track=el.track, cues=track.cues;
 ok(list.length===1&&list[0]===track&&cues.length===0,"insert");
 el.id="cc";el.kind="CAPTIONS";el.label="English";el.srclang="en";
 ok(list.getTrackById("cc")===track&&track.id==="cc"&&track.kind==="captions"
    &&track.label==="English"&&track.language==="en","metadata");
 let changes=0;track.addEventListener("cuechange",()=>changes++);
 el.textContent="\ufeffWEBVTT\r\n\r\nNOTE\r\n\r\norphan\r\n\r\nsecond\r\n00:03.000 --> 00:04.000 align:start\r\nb\r\n\r\nfirst\r\n00:01.000 --> 00:03.000\r\na";
 ok(cues===track.cues&&cues.length===2&&[...cues].map(x=>x.id).join()==="first,second","live ordering");
 const first=cues.getCueById("first");
 ok(first instanceof VTTCue&&first.track===track&&first.text==="a","owner");
 ok(Object.keys(cues).join()==="0,1"&&!Reflect.set(cues,"0","bad"),"read only");
 track.mode="showing";ok(track.activeCues.length===0&&!changes,"no clock");
 el.src="https://b.test/ignored.vtt";
 ok(cues.length===0&&first.track===null&&el.readyState===3,"source changed");
 el.removeAttribute("src");ok(cues.length===2&&el.readyState===2,"restored");
 el.remove();ok(list.length===0&&list[0]===undefined,"detach");
 v.append(el);ok([...list][0]===track,"identity");
 let added=null;list.addEventListener("addtrack",e=>added=e.track);
 const other=v.addTextTrack("chapters");
 ok(added===other&&list[1]===other,"addtrack");
 const c=new VTTCue(1,3,"a"),e=new VTTCue(1,4,"b");
 other.addCue(c);other.addCue(e);other.addCue(c);
 ok(other.cues.length===2&&other.cues[0]===e,"end time tie");
 c.startTime=0;ok(other.cues[0]===c,"start time edit");
 track.addCue(c);ok(other.cues.length===1&&c.track===track&&cues[0]===c,"transfer");
 throws("NotFoundError",()=>other.removeCue(c));
 track.removeCue(c);ok(c.track===null&&cues.length===2,"remove cue");
 ok(changes===0,"no cuechange");
"###,
    );
}

#[test]
fn web36_bitmap_resize_options() {
    check(
        r###"
let order="";
const data=new ImageData(2,2);
const img=await createImageBitmap(data,{valueOf(){order+="x";return 0}},0,1,1,{
    get resizeWidth(){order+="w";return 2},get resizeHeight(){order+="h";return 3}});
ok(order==="xhw"&&img.width===2&&img.height===3,"single conversion");
img.close();
for(const [v,name] of [[.5,"RangeError"],[Infinity,"TypeError"],[2**32,"TypeError"],[20000,"QuotaExceededError"]]){
    let error;
    try{await createImageBitmap(data,{resizeWidth:v})}catch(e){error=e.name}
    ok(error===name,"dimension "+v+" "+error);
}
"###,
    );
}

#[test]
fn regression_indexed_key_errors() {
    check(
        r###"
const K=IDBKeyRange, r=K.only(1);
for(const f of [()=>K.only(),()=>K.bound(1),()=>K.upperBound(),()=>K.lowerBound(),
                ()=>r.includes(),()=>indexedDB.cmp(1)])throws("TypeError",f);
throws("DataError",()=>K.only(undefined));
let seen=0;const cycle=[];
Object.defineProperty(cycle,0,{get(){seen++;return cycle}});
throws("DataError",()=>K.only(cycle));
ok(seen===1,"read once");
const sub=[1];ok(K.only([sub,sub]).includes([[1],[1]]),"sibling");
"###,
    );
}

#[test]
fn web36_canvas_image_data_shape() {
    check(
        r###"
throws("InvalidStateError",()=>new ImageData(new Uint8ClampedArray(0),1));
throws("InvalidStateError",()=>new ImageData(new Uint8ClampedArray(5),1));
throws("IndexSizeError",()=>new ImageData(new Uint8ClampedArray(8),3));
throws("TypeError",()=>new ImageData(1));
const bytes=new Uint8ClampedArray(12);
Object.defineProperty(bytes,"length",{get(){throw Error("shadowed length")}});
const image=new ImageData(bytes,1,{colorSpace:"srgb"});
ok(image.height===3&&image.data===bytes,"derived dimensions");
ok(image.colorSpace==="srgb"&&image.pixelFormat==="rgba-unorm8","format");
throws("QuotaExceededError",()=>new ImageData(16385,1));
"###,
    );
}

#[test]
fn vtt_limits_hold_for_inline_and_programmatic_tracks() {
    check(
        r###"
 const t=d.createElement("track"),video=d.createElement("video");
 const line="00:01.000 --> 00:02.000\nx\n\n";
 t.textContent="WEBVTT\n\n"+line.repeat(512);
 const list=t.track.cues;ok(list.length===512,"exact cue cap");
 throws("QuotaExceededError",()=>t.track.addCue(new VTTCue(1,2,"x")));
 t.textContent+=line;
 throws("QuotaExceededError",()=>list.length);
 t.textContent="WEBVTT\n\n"+line;ok(list.length===1,"recovers");
 const tr=video.addTextTrack("chapters"),c=new VTTCue(0,2,"a".repeat(65536));
 tr.addCue(c);
 throws("QuotaExceededError",()=>c.id="b");
 throws("QuotaExceededError",()=>tr.addCue(new VTTCue(1,2,"x")));
 ok(c.id===""&&tr.cues.length===1,"no partial write");
 tr.removeCue(c);tr.addCue(new VTTCue(1,2,"x"));
 const tracks=video.textTracks;
 for(let i=0;i<31;i++)video.addTextTrack("subtitles");
 ok(tracks.length===32,"exact track cap");
 throws("QuotaExceededError",()=>video.addTextTrack("captions"));
 throws("TypeError",()=>tr.addCue(Object.create(VTTCue.prototype)));
 throws("TypeError",()=>new VTTCue(Infinity,1,"bad"));
"###,
    );
}

#[test]
fn web36_canvas_curve_conversion() {
    check(
        r###"
const g=d.createElement("canvas").getContext("2d");
for(const p of [g,new Path2D()]){
    let calls=0;
    const x={valueOf(){calls++;return 1}};
    p.quadraticCurveTo(x,1,4,4);
    ok(calls===1,"control point");
    throws("TypeError",()=>p.bezierCurveTo(1,2,3,4));
}
g.beginPath();g.bezierCurveTo(1,1,1,1,Infinity,1);
g.lineTo(10,1);g.lineTo(10,10);g.closePath();
ok(!g.isPointInPath(7,3),"no partial curve");
"###,
    );
}

#[test]
fn intl_locale_lists_and_formatter_slots_are_bounded() {
    check(
        r###"
 let calls=0;
 const locales={0:'en-US',get length(){return ++calls===1?1:65},get 1(){throw Error("past declared length")}};
 ok(Intl.getCanonicalLocales(locales).join()==="en-US"&&calls===1,"length snapshot");
 ok(Intl.getCanonicalLocales(["EN-us","zh-hant-tw","en-US"]).join()==="en-US,zh-Hant-TW","canonical");
 ok(Intl.DateTimeFormat.supportedLocalesOf(["ja","tlh","en-us",,"en"]).join()==="ja,en-US,en","supported");
 ok(Intl.NumberFormat.supportedLocalesOf(Array.from({length:1024},(_,i)=>"en-x-"+i)).length===1024,"long list");
 throws("RangeError",()=>Intl.getCanonicalLocales({length:1025}));
 throws("RangeError",()=>Intl.getCanonicalLocales(["en-UK-US"]));
 throws("RangeError",()=>Intl.getCanonicalLocales("en-x"));
 throws("TypeError",()=>Intl.getCanonicalLocales([3]));
 const n=Intl.NumberFormat("en",{style:"currency",currency:"usd"});
 ok(n instanceof Intl.NumberFormat&&n.format===n.format,"stable format");
 const bound=n.format;
 ok(bound(12345)==="$12,345.00"&&n.resolvedOptions().currency==="USD","currency");
 ok(Intl.NumberFormat('en',{style:'currency',currency:'JPY'}).format(20)==="¥20","currency precision");
 ok(Intl.NumberFormat().format(-0)==="-0","negative zero");
 ok(Intl.NumberFormat().format(1e21)==="1,000,000,000,000,000,000,000","large");
 ok(Intl.NumberFormat('en',{style:'percent',maximumFractionDigits:1}).format(.125)==="12.5%","percent");
 const lf=new Intl.ListFormat();
 throws("TypeError",()=>Intl.PluralRules.prototype.select.call(n,1));
 throws("TypeError",()=>Intl.Segmenter.prototype.segment.call(lf,"x"));
 throws("RangeError",()=>Intl.NumberFormat("en",{style:"not-a-style"}));
 throws("RangeError",()=>new Intl.ListFormat("en",{type:"bad"}));
 ok(lf.format(["x".repeat(65530),"y"]).length===65536,"cap");
 throws("RangeError",()=>lf.format(["x".repeat(65531),"y"]));
 throws("RangeError",()=>lf.format(Array(1025).fill("a")));
 const cmp=Intl.Collator("en",{numeric:true});
 ok(cmp.compare===cmp.compare&&cmp.compare("page9","page12")<0,"compare");
 ok(cmp.compare("0009","9")===0&&cmp.compare("n100000000000000000002","n100000000000000000001")>0,"digit runs");
 throws("RangeError",()=>cmp.compare("x".repeat(65537),"x"));
 const seg=new Intl.Segmenter().segment("e\u0301😀x");
 ok(seg.containing().index===0&&seg.containing(3).index===2&&seg.containing(5)===undefined,"segment index");
"###,
    );
}

#[test]
fn web36_canvas_dirty_rectangle() {
    check(
        r###"
const c=d.createElement("canvas");c.width=5;c.height=4;
const g=c.getContext("2d"),src=new ImageData(3,2);
src.data.fill(255);
g.translate(4,4);
g.putImageData(src,1,1,3,2,-2,-1);
const alpha=(x,y)=>g.getImageData(x,y,1,1).data[3];
ok(alpha(1,1)===0&&alpha(2,1)===0&&alpha(2,2)===255&&alpha(3,2)===255,"negative extent");
g.putImageData(src,0,0,-1,-1,2,2);
ok(alpha(0,0)===255&&alpha(1,0)===0,"clipped");
g.putImageData(src,0,0,0,0,0,10);
ok(alpha(1,0)===0,"empty");
throws("TypeError",()=>g.putImageData(src,0,0,2));
"###,
    );
}

#[test]
fn regression_dom_exception_strings() {
    check(
        r###"
const e=new DOMException("\ud800","a\udfff");
ok(e.message.length===1&&e.message.charCodeAt(0)===0xd800&&e.name==="a\udfff","UTF-16");
for(const [k,v] of [["DOMSTRING_SIZE_ERR",2],["NO_DATA_ALLOWED_ERR",6],["VALIDATION_ERR",16]]){
    const desc=Object.getOwnPropertyDescriptor(DOMException,k);
    ok(desc.enumerable&&!desc.configurable&&!desc.writable&&desc.value===v&&e[k]===v,k);
}
ok(new DOMException("","ValidationError").code===0&&new DOMException("","AbortError").code===20,"codes");
"###,
    );
}

#[test]
fn web36_form_control_sizes() {
    check(
        r###"
const i=d.createElement("input"),s=d.createElement("select"),t=d.createElement("textarea");
ok(i.size===20&&s.size===0&&t.rows===2&&t.cols===20,"defaults");
i.size=9;s.size=4;t.rows=5;t.cols=18;
ok(i.getAttribute("size")==="9"&&s.getAttribute("size")==="4"&&t.getAttribute("rows")==="5"&&t.cols===18,"write");
throws("IndexSizeError",()=>i.size=0);
ok(i.size===9,"unchanged");
t.setAttribute("rows"," +12px");t.setAttribute("cols","-3");s.removeAttribute("size");
ok(t.rows===12&&t.cols===20&&s.size===0,"live");
throws("TypeError",()=>Reflect.get(HTMLTextAreaElement.prototype,"rows",i));
"###,
    );
}

#[test]
fn intl_utc_and_prototype_helpers_ignore_replaced_formatters() {
    check(
        r###"
 const f=Intl.DateTimeFormat("en-US",{dateStyle:"full",timeZone:"UTC"});
 ok(f.format===f.format&&f.format(0)==="Thursday, January 1, 1970","weekday");
 ok(new Intl.DateTimeFormat("en",{timeStyle:"short",hour12:false,timeZone:"UTC"}).format(0)==="00:00","time");
 ok(new Intl.DateTimeFormat("en",{dateStyle:"short",timeZone:"UTC"}).format(0)==="1/1/70","short");
 throws("TypeError",()=>Intl.DateTimeFormat("en",{dateStyle:"short",year:"numeric"}));
 throws("RangeError",()=>Intl.DateTimeFormat("en",{timeZone:"Europe/Nowhere"}));
 const z=(timeZone,o,t=1798000000000)=>new Date(t).toLocaleString("en",{timeZone,...o});
 ok(z("Europe/Stockholm")==="12/23/2026, 5:26:40 AM","Stockholm");
 ok(z("europe/stockholm",{hour:"numeric",timeZoneName:"short"})==="5 AM GMT+1","zone name");
 ok(z("America/New_York",{timeStyle:"long"})==="11:26:40 PM EST","New York");
 ok(z("America/New_York",{timeStyle:"long"},1783000000000)==="9:46:40 AM EDT","summer");
 ok(z("Asia/Kolkata",{timeStyle:"full"})==="9:56:40 AM India Standard Time","zone in full");
 ok(z("UTC",{timeZoneName:"long",hour:"numeric"})==="4 AM Coordinated Universal Time","UTC");
 ok(Intl.DateTimeFormat("en",{timeZone:"asia/tokyo"}).resolvedOptions().timeZone==="Asia/Tokyo","canonical");
 throws("TypeError",()=>Intl.DateTimeFormat("en",{dateStyle:"short",timeZoneName:"short"}));
 throws("RangeError",()=>f.format(NaN));
 const bad=()=>{throw Error("replaced")};
 for(const C of [Intl.Collator,Intl.NumberFormat,Intl.DateTimeFormat]){
    Object.defineProperty(C.prototype,C===Intl.Collator?"compare":"format",{get:bad});
    Object.setPrototypeOf(C,bad);
 }
 String.prototype.toUpperCase=Date.prototype.getUTCDay=Number.prototype.toFixed=bad;
 ok((1234.5).toLocaleString()==="1,234.5","number helper");
 ok(new Date(0).toLocaleDateString("en",{weekday:"short",timeZone:"UTC"})==="Thu","date helper");
 ok(new Date(0).toLocaleTimeString(undefined,{timeZone:"UTC"})==="12:00:00 AM","time helper");
 ok(new Date(0).toLocaleString(undefined,{timeZone:"UTC"})==="1/1/1970, 12:00:00 AM","date and time");
 ok(new Date(NaN).toLocaleString()==="Invalid Date","invalid date");
 ok("p2".localeCompare("p12","en",{numeric:true})<0,"independent compare");
"###,
    );
}

#[test]
fn web36_text_control_metadata() {
    check(
        r###"
for(const tag of ["input","textarea"]){
    const c=d.createElement(tag);c.value="a😀b";
    ok(c.textLength===4,"utf16");
    c.setRangeText("x",1,3);
    ok(c.textLength===3,"editing");
    c.dirName="direction";
    ok(c.getAttribute("dirname")==="direction","dirName");
    Object.defineProperty(c,"value",{get(){throw Error("shadow")}});
    ok(c.textLength===3,"native value");
}
const t=d.createElement("textarea");t.wrap="hard";
ok(t.getAttribute("wrap")==="hard","wrap");
throws("TypeError",()=>Reflect.get(HTMLInputElement.prototype,"textLength",t));
"###,
    );
}

#[test]
fn intl_first_use_keeps_the_original_builtins() {
    check(
        r###"
 const bad=()=>{throw Error("unexpected hook")};
 Date.prototype.getUTCDay=Number.prototype.toFixed=String.prototype.toUpperCase=bad;
 String.prototype.toLowerCase=WeakMap.prototype.get=WeakMap.prototype.set=bad;
 Object.defineProperty(Array.prototype,"0",{set:bad,configurable:true});
 Array.prototype[Symbol.iterator]=bad;
 const s=new Date(0).toLocaleDateString("EN-us",{weekday:"long",timeZone:"UTC"});
 ok(s==="Thursday","first use");
 ok(new Intl.NumberFormat("en",{style:"currency",currency:"eur"}).format(9)==="€9.00","captured currency");
 ok(Intl.Collator("en",{sensitivity:"base"}).compare("ABC","abc")===0,"case");
 ok(Intl.Collator("en",{caseFirst:"upper"}).compare("ABC","abc")<0,"case first");
"###,
    );
}

#[test]
fn web36_intl_segment_receivers() {
    check(
        r###"
const g=new Intl.Segmenter(),x=g.segment("abc"),y=g.segment("😀z");
ok(x.containing===y.containing&&!Object.keys(x).length,"shared methods");
ok(x.containing.call(y,1).segment==="😀","borrowed method");
const it=x[Symbol.iterator];
ok(it.call(y).next().value.input==="😀z","borrowed iterator");
throws("TypeError",()=>it.call({}));
throws("TypeError",()=>x.containing.call(g,0));
ok([...x].length===3&&[...y].length===2,"independent");
"###,
    );
}

#[test]
fn text_control_direction_and_selection_notifications_follow_the_editor() {
    check(
        r###"
 for (const tag of ["input","textarea"]){
   const t=d.createElement(tag);m.append(t);t.value="a😀bc";
   let log="";
   t.onselect=()=>log+="s";t.onselectionchange=()=>log+="c";
   t.setSelectionRange(1,3);
   await Promise.resolve();
   ok(log==="sc"&&t.selectionDirection==="none","undirected");
   t.setSelectionRange(1,3);
   t.selectionDirection="none";
   await Promise.resolve();
   ok(log==="sc","no repeat "+log);
   t.selectionDirection={toString(){return "backward"}};
   t.selectionStart=2;
   await Promise.resolve();
   ok(log==="scsc"&&t.selectionDirection==="backward"&&t.selectionStart===1,"backwards "+log);
   t.setRangeText("X",2,3,"select");
   ok(t.value==="aXbc"&&t.selectionStart===1&&t.selectionEnd===2,"scalar replacement");
   t.selectionEnd=0;ok(t.selectionStart===0,"collapse");
   t.selectionStart=99;ok(t.selectionEnd===4&&t.selectionStart===4,"clamp");
   t.selectionDirection="backward";
   t.value="1234";ok(t.selectionDirection==="none","new value drops old direction");
   t.setRangeText({toString(){t.value="abcd";t.setSelectionRange(1,3);return "_"}});
   ok(t.value==="a_d","conversion before snapshot");
   throws("IndexSizeError",()=>t.setRangeText("bad",8,7));
   throws("TypeError",()=>t.setSelectionRange(2));
   throws("TypeError",()=>t.setRangeText("bad",0,2,"wrong"));
 }
"###,
    );
}

#[test]
fn web36_canvas_line_dash_sequence() {
    check(
        r###"
const g=d.createElement("canvas").getContext("2d");
let n=0;
g.setLineDash([{valueOf(){return ++n}},2,3]);
ok(n===1&&g.getLineDash().join()==="1,2,3,1,2,3","once");
throws("TypeError",()=>g.setLineDash([-1,Symbol()]));
throws("TypeError",()=>g.setLineDash("123"));
g.setLineDash([NaN]);
throws("QuotaExceededError",()=>g.setLineDash(Array(257).fill(1)));
ok(g.getLineDash()[0]===1,"unchanged");
"###,
    );
}

#[test]
fn text_control_selection_uses_the_original_interface() {
    check(
        r###"
 const t=d.createElement("input");
 for (const type of ["email","number","date","time","week","datetime-local","month","image","range","checkbox","file"]){
   t.type=type;
   ok(t.selectionStart===null&&t.selectionEnd===null&&t.selectionDirection===null,type);
   throws("InvalidStateError",()=>t.selectionEnd=0);
   throws("InvalidStateError",()=>t.setSelectionRange(0,0));
   throws("InvalidStateError",()=>t.setRangeText("bad"));
 }
 t.type="text";t.value="abc";t.setSelectionRange(0,1);
 throws("InvalidStateError",()=>t.setRangeText({toString(){t.type="number";return "bad"}}));
 t.type="text";t.value="abc";t.setSelectionRange(0,1);
 const input=HTMLInputElement.prototype,prop=k=>Object.getOwnPropertyDescriptor(input,k);
 const read=prop("value").get;
 throws("TypeError",()=>input.setSelectionRange.call(d.createElement("textarea"),0,2));
 const trap=()=>{throw Error("page property")};
 Object.defineProperty(t,"value",{get:trap,set:trap});
 Object.defineProperty(t,"selectionEnd",{get:trap});
 t.selectionStart=1;t.selectionDirection="forward";
 t.setRangeText("_",1,2,"end");
 ok(read.call(t)==="a_c"&&t.selectionStart===2,"native value");
"###,
    );
}

#[test]
fn web36_svg_owner_element() {
    check(
        r###"
const svg=name=>d.createElementNS("http://www.w3.org/2000/svg",name);
const outer=svg("svg"),inner=svg("svg"),group=svg("g"),circle=svg("circle");
outer.append(inner);inner.append(group);group.append(circle);
ok(outer.ownerSVGElement===null&&inner.ownerSVGElement===outer,"roots");
ok(circle.ownerSVGElement===inner,"nearest");
Object.defineProperty(group,"parentNode",{get(){throw Error("override")}});
outer.append(group);
ok(circle.ownerSVGElement===outer,"move");
d.createElement("svg").append(group);
ok(circle.ownerSVGElement===null,"namespace");
throws("TypeError",()=>Reflect.get(SVGElement.prototype,"ownerSVGElement",a));
"###,
    );
}

#[test]
fn typed_lists_keep_top_level_components_and_check_the_receiver() {
    check(
        r###"
 const v=CSSStyleValue.parseAll("font-family",'"Smith, Doe", serif');
 ok(v.length===2&&String(v[0])==='"Smith, Doe"'&&v[1].value==="serif","quoted");
 ok(String(CSSStyleValue.parse("font-family",'"Smith, Doe", serif'))==='"Smith, Doe"',"first");
 const gradients=CSSStyleValue.parseAll("background-image","linear-gradient(red, blue), url(a.png)");
 ok(gradients.length===2&&gradients[0] instanceof CSSImageValue&&gradients[1] instanceof CSSImageValue,"images");
 const map=a.attributeStyleMap;
 map.set("font-family",'"One, Two"');map.append("font-family","serif");
 ok(map.getAll("font-family").length===2,"map");
 const log=[];map.forEach((values,key,self)=>log.push(key,values.length,self===map));
 ok(log.join()==="font-family,2,true","forEach");
 map.set("--raw","a,b,c");ok(map.getAll("--raw").length===1,"unparsed");
 const ro=a.computedStyleMap();
 throws("TypeError",()=>StylePropertyMap.prototype.set.call(ro,"color","red"));
 throws("TypeError",()=>StylePropertyMap.prototype.clear.call(ro));
 throws("TypeError",()=>map.get.call({},"width"));
 throws("TypeError",()=>map.set("--raw","x","y"));
 throws("QuotaExceededError",()=>map.set("--raw","x".repeat(65535)));
 throws("QuotaExceededError",()=>CSSStyleValue.parse("font-family","a,".repeat(256)+"b"));
 throws("QuotaExceededError",()=>CSSStyleValue.parse("--raw","a".repeat(65537)));
 ok(String(map.get("--raw"))==="a,b,c","atomic");
 map.set("font-family","a,".repeat(255)+"b");
 throws("QuotaExceededError",()=>map.append("font-family","extra"));
 ok(map.getAll("font-family").length===256,"append preserves prior value");
"###,
    );
}

#[test]
fn typed_math_uses_live_magnitudes_and_private_unit_groups() {
    check(
        r###"
 const p=CSS.px(2),value=p.add(CSS.in(1)).sub(CSS.px(2));
 ok(value.to("px").value===96,"initial");
 p.value=8;
 ok(value.to("px").value===102,"live");
 ok(CSS.in(2).div(CSS.px(16)).to("number").value===12,"cancelled");
 ok(CSS.px(1).mul(CSS.ms(200)).div(CSS.s(1)).to("px").value===.2,"compound");
 const nested=value.add(CSS.percent(30)).sub(CSS.percent(5));
 const a=nested.toSum("percent","px").values;
 ok(a.length===2&&a[0].value===25&&a[1].value===102,"mixed sum");
 throws("TypeError",()=>nested.to("px"));
 throws("TypeError",()=>nested.toSum("in"));
 throws("TypeError",()=>CSS.em(3).div(CSS.px(2)).to("number"));
 throws("RangeError",()=>CSS.px(3).div(0));
 throws("QuotaExceededError",()=>p.add(...Array(32).fill(p)));
 throws("QuotaExceededError",()=>p.toSum(...Array(33).fill("px")));
 const long=CSS.px(1);
 Object.defineProperty(long,"toString",{value:()=>"x".repeat(65536)});
 ok(String(long.add(p))==="9px"&&String(long.add(CSS.em(2)))==="calc(1px + 2em)","own text");
"###,
    );
}

#[test]
fn sanitizer_scopes_rule_dictionaries_and_always_runs_the_baseline() {
    check(
        r###"
 const href={name:"href",namespace:null};
 const aRule={name:"a",attributes:[href,"data-url","onclick","style"]};
 const config={elements:[aRule,{name:"p",removeAttributes:["title"]},"script","iframe",
    {name:"i",namespace:"http://www.w3.org/2000/svg"}],attributes:["title",{name:"id",namespace:"urn:other"}],
    replaceWithChildrenElements:[{name:"aside"}]};
 const s=new Sanitizer(config);
 href.name="id";aRule.attributes.length=0;
 const snapshot=s.get();snapshot.elements[0].attributes.length=0;
 const html="<aside><a id=q title=t data-url=u href=/safe onclick=ignored style='color:red'>OK</a>"+
    "<p title=x data-url=no>x</p><a href='java&#x0a;script:ignored'>bad</a><i>foreign</i>"+
    "<script>ignored</script><iframe src=/other></iframe></aside>";
 for(const node of [m,Document.parseHTML(html,{sanitizer:s}).body]){
    if(node===m)m.setHTML(html,{sanitizer:s});
    ok(node.textContent==="OKxbad","contents");
    const link=node.firstElementChild;
    ok(link.title==="t"&&link.getAttribute("href")==="/safe"&&link.dataset.url==="u","allowed");
    ok(!node.querySelector("script,iframe,[id],[onclick],[style],p[title],p[data-url]"),"removed");
    ok(!node.lastElementChild.hasAttribute("href"),"script URL");
 }
 const removed=new Sanitizer({removeAttributes:["href"],elements:[{name:"a",attributes:["href"]}]});
 m.setHTML("<a href=/x>x</a>",{sanitizer:removed});
 ok(!m.firstChild.hasAttribute("href"),"global removal");
 throws("TypeError",()=>Sanitizer.prototype.get.call({}));
 throws("TypeError",()=>Element.prototype.setHTML.call(null,"x"));
 throws("TypeError",()=>new Sanitizer({elements:[{name:"b",attributes:[],removeAttributes:[]}]}));
"###,
    );
}

#[test]
fn sanitizer_counts_nested_configuration_before_mutating_a_target() {
    check(
        r###"
 const original=m.innerHTML;
 const config=n=>({elements:[{name:"a",attributes:Array(n).fill("title")}]});
 ok(new Sanitizer(config(255)).get().elements[0].attributes.length===255,"exact");
 throws("QuotaExceededError",()=>m.setHTML("<a>discarded</a>",{sanitizer:config(256)}));
 throws("QuotaExceededError",()=>new Sanitizer({elements:[{name:"p",namespace:"x".repeat(129)}]}));
 throws("QuotaExceededError",()=>new Sanitizer({elements:[{name:"p",attributes:["x".repeat(129)]}]}));
 throws("QuotaExceededError",()=>new Sanitizer({elements:[{name:"p",attributes:Array(200).fill("x".repeat(100))}]}));
 ok(m.innerHTML===original,"unchanged");
 let calls=0;
 const dict={get name(){calls++;return "A"},get attributes(){calls++;return ["title"]}};
 const s=new Sanitizer({elements:[dict]});
 const trap=()=>{throw Error("unexpected hook")};
 Object.prototype.toJSON=Array.prototype.toJSON=JSON.parse=JSON.stringify=WeakMap.prototype.get=trap;
 m.setHTML("<a title=t id=bad>x</a>",{sanitizer:s});
 ok(calls===2&&s.get().elements[0].name==="a"&&m.firstChild.title==="t"&&!m.firstChild.id,"copy");
"###,
    );
}

#[test]
fn invoker_targets_are_weak_scoped_references_with_attribute_fallback() {
    check(
        r###"
 const t=d.createElement("button"),fragment=d.createDocumentFragment();
 const other=d.createElement("p");other.id="a";fragment.append(t,other);
 t.setAttribute("commandfor","a");
 ok(t.commandForElement===other,"fragment");
 t.commandForElement=a;
 ok(t.commandForElement===null,"different root");
 m.append(t);
 ok(t.commandForElement===a&&t.getAttribute("commandfor")==="","moved");
 t.setAttribute("commandfor","");
 ok(t.commandForElement===null,"same-value clears reference");
 t.commandForElement=a;t.setAttribute("commandfor","b");
 ok(t.commandForElement===b,"changed attribute");
 t.commandForElement=a;t.removeAttribute("commandfor");t.setAttribute("commandfor","");
 ok(t.commandForElement===null,"cleared after removal");
 t.popoverTargetElement=a;t.commandForElement=b;
 ok(t.popoverTargetElement===a&&t.commandForElement===b,"independent");
 t.setAttribute("popovertarget","b");ok(t.popoverTargetElement===b,"replaced popover");
 t.popoverTargetElement=other;ok(t.popoverTargetElement===null,"scoped popover");
 m.append(other);ok(t.popoverTargetElement===other,"reconnected");
 t.commandForElement=null;ok(!t.hasAttribute("commandfor"),"removed");
 throws("TypeError",()=>t.commandForElement={nodeType:1});
 throws("TypeError",()=>t.popoverTargetElement=d.createTextNode("x"));
 throws("TypeError",()=>new CommandEvent("command",{source:{nodeType:1}}));
 const inert=d.implementation.createHTMLDocument("");
 t.commandForElement=inert.body;ok(t.commandForElement===null,"inert");
"###,
    );
}

#[test]
fn invoker_moves_do_not_trigger_removal_or_insertion_callbacks() {
    check(
        r###"
 const parent=d.createElement("aside"),opener=d.createElement("button");
 m.append(parent,opener);
 let connected=0,disconnected=0;
 class Item extends HTMLElement{
    connectedCallback(){connected++} disconnectedCallback(){disconnected++}
 }
 customElements.define("x-move-keeping",Item);
 const item=d.createElement("x-move-keeping");m.append(item);
 await Promise.resolve();
 parent.moveBefore(item,null);await Promise.resolve();
 ok(connected===1&&disconnected===0,"reactions "+connected+","+disconnected);
 throws("HierarchyRequestError",()=>parent.moveBefore(d.createElement("div"),null));
 throws("NotFoundError",()=>parent.moveBefore(item,opener));
"###,
    );
}

#[test]
fn xml_document_copies_keep_their_type_and_ownership() {
    check(
        r###"
const parser=new DOMParser();
for(const type of ["text/xml","application/xml","application/xhtml+xml","image/svg+xml"]){
    const src=parser.parseFromString('<?keep value?><Root><Child/></Root>',type);
    for(const deep of [false,true]){
        const copy=src.cloneNode(deep);
        ok(copy!==src&&copy instanceof XMLDocument&&copy.contentType===type,"mime "+type);
        ok(copy.ownerDocument===null&&copy.defaultView===null,"inert");
        ok(copy.createElement("Mixed").nodeName==="Mixed","case preserved");
        throws("InvalidStateError",()=>copy.open());
        if(deep){
            ok(copy.isEqualNode(src)&&copy.documentElement!==src.documentElement,"deep clone");
            ok(copy.firstChild.ownerDocument===copy&&copy.documentElement.firstChild.ownerDocument===copy,"ownership");
        }else ok(!copy.firstChild,"empty");
    }
}
const html=d.cloneNode(true);
ok(html.contentType==="text/html"&&!(html instanceof XMLDocument)&&html.doctype.ownerDocument===html,"HTML clone");
"###,
    );
}

#[test]
fn xml_document_factory_uses_the_namespace_for_the_mime_type() {
    check(
        r###"
const impl=d.implementation;
for(const [ns,type] of [["http://www.w3.org/2000/svg","image/svg+xml"],
    ["http://www.w3.org/1999/xhtml","application/xhtml+xml"],
    ["urn:example","application/xml"],[null,"application/xml"]]){
    for(const name of ["","Root"]){
        const x=impl.createDocument(ns,name);
        ok(x instanceof XMLDocument&&x.contentType===type,"factory "+ns+" "+name+" "+x.contentType);
        ok(!!x.documentElement===!!name,"root");
        if(name)ok(x.documentElement.namespaceURI===ns,"namespace");
    }
}
"###,
    );
}

#[test]
fn xml_doctype_import_and_adoption_preserve_ids_and_document_order() {
    check(
        r###"
const impl=d.implementation,s=new XMLSerializer();
const type=impl.createDocumentType("Root","-//Example//EN","urn:example");
const source=impl.createDocument(null,"Root",type),target=impl.createDocument(null,"Root");
const other=target.importNode(type,true);
ok(other!==type&&type.isEqualNode(other)&&other.ownerDocument===target&&!other.parentNode,"import");
ok(type.parentNode===source&&type.ownerDocument===source,"source untouched");
throws("HierarchyRequestError",()=>target.appendChild(other));
target.insertBefore(other,target.documentElement);
const before=source.cloneNode(true);
ok(before.doctype!==type&&before.doctype.ownerDocument===before&&before.isEqualNode(source),"doctype cloned");
throws("HierarchyRequestError",()=>target.insertBefore(type,target.documentElement));
ok(source.doctype===type&&type.ownerDocument===source&&target.doctype===other,"atomic reject");
ok(target.adoptNode(type)===type&&!source.doctype&&type.ownerDocument===target&&!type.parentNode,"adopt");
target.replaceChild(type,other);
ok(target.doctype===type&&other.parentNode===null,"replace");
const expected='<!DOCTYPE Root PUBLIC "-//Example//EN" "urn:example">';
ok(s.serializeToString(type)===expected,"public and system");
ok(s.serializeToString(before)===expected+'<Root></Root>',"document");
ok(s.serializeToString(impl.createDocumentType("html"))==="<!DOCTYPE html>","plain");
ok(s.serializeToString(impl.createDocumentType("r","","urn:id"))==='<!DOCTYPE r SYSTEM "urn:id">',"system");
ok(s.serializeToString(impl.createDocumentType("r","id"))==='<!DOCTYPE r PUBLIC "id">',"public only");
throws("QuotaExceededError",()=>impl.createDocumentType("r","x".repeat(16384),"x"));
for(const name of ["","1root",".x","a::b","<x","a/b","a\u000bb","\u00a0","🍒"]){
    const dt=impl.createDocumentType(name);
    ok(dt.name===name&&dt.nodeName===name,"doctype name "+name);
}
for(const name of ["a\0b","a b",">","\t","\f","\n","\r","a".repeat(1025)]){
    throws("InvalidCharacterError",()=>impl.createDocumentType(name));
}
"###,
    );
}

#[test]
fn rejected_foreign_insertions_keep_nodes_in_the_source_document() {
    check(
        r###"
const source=d.implementation.createDocument(null,"Root"), root=source.documentElement;
const dest=d.implementation.createDocument(null,"R",d.implementation.createDocumentType("R"));
const input=source.createDocumentFragment(),first=source.createElement("A"),second=source.createElement("B");
input.append(first,second);
const observer=new MutationObserver(()=>{});
observer.observe(source,{childList:true,subtree:true});
observer.observe(input,{childList:true});
throws("HierarchyRequestError",()=>dest.appendChild(root));
throws("HierarchyRequestError",()=>dest.replaceChild(root,dest.doctype));
throws("HierarchyRequestError",()=>dest.replaceChild(input,dest.documentElement));
ok(source.documentElement===root&&root.ownerDocument===source,"root");
ok(input.firstChild===first&&input.lastChild===second&&first.ownerDocument===source&&second.ownerDocument===source,"two roots");
first.replaceWith("text");
const text=input.firstChild;
observer.takeRecords();
throws("HierarchyRequestError",()=>dest.replaceChild(input,dest.documentElement));
throws("HierarchyRequestError",()=>dest.insertBefore(text,dest.documentElement));
ok(text.parentNode===input&&text.ownerDocument===source&&second.parentNode===input,"text");
ok(observer.takeRecords().length===0,"no speculative detach");
text.remove();
const old=dest.documentElement;
ok(dest.replaceChild(input,old)===old&&dest.documentElement===second&&!input.firstChild,"valid fragment");
ok(second.ownerDocument===dest&&input.ownerDocument===source,"fragment stays behind");
ok(dest.replaceChild(root,second)===second&&dest.documentElement===root&&!source.documentElement,"valid root");
"###,
    );
}

/// Web IDL `[Replaceable]`: a page's own global of the same name takes the place of the
/// attribute, before and after its binding is in use, also in strict code.
#[test]
fn a_page_may_have_globals_named_as_attributes_of_the_window() {
    check(REPLACEABLE);
    check(&format!(
        "for(const k of names())try{{void window[k]}}catch{{}}{REPLACEABLE}"
    ));
}
const REPLACEABLE: &str = r###"
function names(){return ["screen","navigation","innerWidth","innerHeight","devicePixelRatio","scrollX","scrollY",
    "pageXOffset","pageYOffset","visualViewport","outerWidth","screenX","clientInformation"]}
const old=Object.getOwnPropertyDescriptor(window,"screen");
(function(){"use strict";for(const k of names()){
    window[k]="mine "+k;
    const d=Object.getOwnPropertyDescriptor(window,k);
    ok(window[k]==="mine "+k&&d.writable&&d.enumerable&&d.configurable,k);
}})();
ok(typeof matchMedia("print").matches==="boolean"&&typeof Screen==="function","binding");
ok(screen==="mine screen"&&navigation==="mine navigation","kept after the install");
ok(old.get.call(window).colorDepth===24,"saved getter");
(0,eval)("var screen=5");
ok(window.screen===5,"var");
"###;

#[test]
fn token_lists_of_frames_forms_and_icon_links() {
    check(
        r###"
const f=d.createElement("iframe"),list=f.sandbox;
ok(list===f.sandbox&&list instanceof DOMTokenList&&!f.hasAttribute("sandbox")&&list.length===0,"empty");
f.sandbox="allow-scripts allow-forms";
ok(f.getAttribute("sandbox")==="allow-scripts allow-forms"&&list[1]==="allow-forms"&&String(list)===list.value,"set");
list.add("allow-popups");list.remove("allow-scripts");
ok(f.getAttribute("sandbox")==="allow-forms allow-popups"&&f.classList.length===0,"edit");
ok(list.supports("Allow-Same-Origin")&&!list.supports("allow-everything")&&!list.supports("__proto__"),"supports");
const form=d.createElement("form");form.relList.add("noopener");
ok(form.getAttribute("rel")==="noopener"&&form.relList.supports("noreferrer"),"form");
const link=d.createElement("link");link.sizes="16x16 32x32";
ok(link.sizes.contains("32x32")&&link.getAttribute("sizes")==="16x16 32x32"&&link.relList.length===0,"sizes");
throws("TypeError",()=>link.sizes.supports("any"));
const get=Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype,"sandbox").get;
throws("TypeError",()=>get.call(form));
"###,
    );
}

/// The walk answers a first predicate on an attribute itself. The same question put so that it
/// does not has to give the same nodes.
#[test]
fn xpath_predicates_on_attributes_go_along_with_the_walk() {
    check_within(
        r#"
 m.innerHTML=`<div class="one two" ID=x>t<p class=two>a</p><!--c--><svg viewBox="0 0 1 1" class="two one"><g CLASS=two /></svg></div>
   <div class=""><p title=one class="on">b</p><b data-a="'">c</b></div><div>d</div><p class="one">e</p>`;
 const all=(x,n=d)=>{const r=d.evaluate(x,n,null,7,null),a=[];for(let i=0;i<r.snapshotLength;i++)a.push(r.snapshotItem(i));return a};
 const nodes=[d,...all("//node()"),...all("//@*")];
 let some=0;
 for(const [quick,slow] of [["@class","boolean(@class)"],["@CLASS","boolean(@CLASS)"],["@viewbox","boolean(@viewbox)"],
   ["@viewBox","boolean(@viewBox)"],["@class='two'","string(@class)='two'"],["@class=''","@class and string(@class)=''"],
   ["contains(@class,'one')","contains(string(@class),'one')"],["contains(@class,'')","contains(string(@class),'')"],
   ["starts-with(@class,'one')","starts-with(string(@class),'one')"],['@data-a="\'"','string(@data-a)="\'"'],
   ["contains(@class,'\ud83d')","contains(string(@class),'\ud83d')"]])
   for(const step of ["//div","//*","//node()","//p","descendant-or-self::node()","following::*","ancestor::*","self::node()","..","preceding-sibling::*","*"])
     for(const rest of ["","[2]","[last()]","/@class","[@title]"])
       for(const n of nodes){
         const x=all(step+"["+quick+"]"+rest,n),y=all(step+"["+slow+"]"+rest,n);
         some+=x.length;
         ok(x.length===y.length&&x.every((v,i)=>v===y[i]),step+"["+quick+"]"+rest);
       }
 ok(some>1000,"found "+some);
 "#,
        // As above.
        Limits {
            deadline: Some(std::time::Duration::from_secs(30)),
            ..Limits::default()
        },
    );
}
