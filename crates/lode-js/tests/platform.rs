use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};
fn check(src: &'static str) {
    std::thread::Builder::new().stack_size(128<<20).spawn(move||{
        let d=lode_html::parse_document("<!doctype html><body><main><p id=a>one</p><p id=b>two</p></main>").document;
        let mut c=JsContext::new(Limits::default());
        c.attach_document(Rc::new(RefCell::new(d))).unwrap();
        let prelude="const d=document, m=d.querySelector('main'),a=m.firstChild,b=m.lastChild; function ok(v,k){if(!v)throw Error(k)} function throws(name,fn){try{fn()}catch(e){if(e.name===name)return;throw e;}throw Error('missing '+name)}";
        assert_eq!(c.eval(&format!("{prelude}\n{src}\ntrue")),Ok(Value::Bool(true)));
        assert_eq!(c.eval("globalThis.asyncResult ?? true"),Ok(Value::Bool(true)));
    }).unwrap().join().unwrap();
}

#[test]
fn tree_position_and_transfer() {
    check(
        r###"
    ok(a.compareDocumentPosition(b)===4 && b.compareDocumentPosition(a)===2,"siblings");
    ok(m.compareDocumentPosition(a)===20 && b.compareDocumentPosition(m)===10,"ancestors");
    ok(a.isConnected && a.getRootNode()===d && a.isSameNode(a),"connected");
    let other=new DOMParser().parseFromString("<p><b>x</b></p>","text/html"),p=other.querySelector("p"), child=p.firstChild;
    const c=d.importNode(p,true);
    ok(c!==p && c.ownerDocument===d && c.isEqualNode(p),"import");
    ok((p.compareDocumentPosition(c)&33)===33 && !c.isConnected,"disconnected");
    ok(p===d.adoptNode(p) && p.ownerDocument===d && child===p.firstChild && child.ownerDocument===d,"adopt");
    m.append(p);ok(p.isConnected && !other.querySelector("p"),"attached");
    throws("NotSupportedError",()=>d.adoptNode(d));"###,
    );
}

#[test]
fn walker_filters_and_live_iterator() {
    check(
        r###"
    let f={acceptNode(n){return n===a?2:1}},w=d.createTreeWalker(m,NodeFilter.SHOW_ALL,f);
    ok(w.nextNode()===b && w.firstChild()===b.firstChild && w.parentNode()===b,"walker");
    ok(w.previousNode()===m,"reverse");
    throws("TypeError",()=>NodeIterator.prototype.nextNode.call(w));
    let it=d.createNodeIterator(m,1,n=>n===m?3:1);
    throws("TypeError",()=>TreeWalker.prototype.previousNode.call(it));
    ok(it.nextNode()===a,"first");
    a.remove();ok(it.referenceNode===m && it.nextNode()===b,"removed after");
    it.previousNode();b.remove();ok(it.referenceNode===m && !it.pointerBeforeReferenceNode,"removed before");
    let bad=d.createNodeIterator(m,1,()=>bad.nextNode());
    throws("InvalidStateError",()=>bad.nextNode());
    m.append(b);let err=d.createTreeWalker(m,1,()=>{throw RangeError('x')});
    throws("RangeError",()=>err.nextNode());"###,
    );
}

#[test]
fn live_boundary_points_and_text_operations() {
    check(
        r###"
    let r=d.createRange(),t=a.firstChild;
    r.selectNodeContents(t);r.setStart(t,1);ok(String(r)==="ne","text");
    t.replaceData(0,1,"abc");ok(r.startOffset===0&&r.endOffset===5,"replace");r.setStart(t,3);
    const tail=t.splitText(4);
    ok(r.endContainer===tail&&r.endOffset===1&&String(r)==="ne","split");
    a.normalize();ok(r.endContainer===t&&r.endOffset===5&&String(r)==="ne","merge");
    const clone=r.cloneRange();r.selectNode(b);m.prepend(d.createElement("br"));
    ok(r.startOffset===2&&r.endOffset===3&&r.intersectsNode(b),"insert");
    a.remove();ok(clone.collapsed&&clone.startContainer===m&&clone.startOffset===1,"remove");
    r.deleteContents();ok(r.collapsed&&!b.isConnected,"delete");"###,
    );
}

#[test]
fn range_attribute_endpoints_are_zero_length_even_when_the_value_changes() {
    check(
        r###"
    a.setAttribute("data-x","nonempty");
    const attr=a.getAttributeNode("data-x"), r=d.createRange();
    throws("WrongDocumentError",()=>r.comparePoint(attr,1));
    throws("InvalidNodeTypeError",()=>new StaticRange({startContainer:attr,startOffset:0,endContainer:attr,endOffset:0}));
    r.setEnd(attr,0);
    const copy=r.cloneRange();
    attr.value="changed";a.removeAttribute("data-x");
    ok(r.collapsed&&r.commonAncestorContainer===attr&&copy.startContainer===attr,"identity");
    ok(!r.intersectsNode(a)&&r.intersectsNode(attr)&&r.comparePoint(attr,0)===0,"compare");
    throws("IndexSizeError",()=>r.setStart(attr,1));
    throws("HierarchyRequestError",()=>r.insertNode(b));
    ok(b.parentNode===m&&String(r)===""&&!r.cloneContents().firstChild,"empty");
    r.selectNodeContents(a);ok(String(r)==="one"&&copy.startContainer===attr,"back in tree");
    r.selectNodeContents(attr);
    throws("WrongDocumentError",()=>r.compareBoundaryPoints(0,d.createRange()));
    "###,
    );
}

#[test]
fn range_rect_lists_use_private_factories_after_page_overrides() {
    check(
        r###"
    const r=d.createRange();
    ok(typeof Object.getOwnPropertyDescriptor(window,"DOMRectList").get==="function","still lazy");
    const list=r.getClientRects(), List=DOMRectList;
    ok(!Array.isArray(list)&&list instanceof List&&list.length===0,"empty list");
    ok(list.item(-1)===null&&list.item(0)===null&&Array.from(list).length===0,"access");
    throws("TypeError",()=>new List());
    throws("TypeError",()=>List.prototype.item.call({},0));
    throws("TypeError",()=>list.item());
    window.DOMRectList=function(){throw Error("page constructor")};
    ok(r.getClientRects() instanceof List,"private factory");
    "###,
    );
}

#[test]
fn partial_fragments_and_selection() {
    check(
        r###"
    let r=new Range();
    r.setStart(a.firstChild,1); r.setEnd(b.firstChild,2);
    ok(r.commonAncestorContainer===m && r.comparePoint(a,0)===-1 && r.isPointInRange(m,1),"compare");
    ok(r.cloneContents().textContent==="netw" && String(r)==="netw","clone");
    throws("InvalidStateError",()=>r.surroundContents(d.createElement("div")));
    const sel=getSelection();sel.addRange(r);sel.addRange(new Range());
    ok(sel===d.getSelection()&&String(sel)==="netw"&&sel.rangeCount===1,"selection");
    const f=r.extractContents();ok(f.textContent==="netw"&&a.textContent==="o"&&b.textContent==="o"&&r.collapsed,"extract");
    r.insertNode(f);ok(m.textContent==="onetwo","insert");
    r.selectNodeContents(a);r.surroundContents(d.createElement("b"));
    ok(a.firstChild.nodeName==="B"&&r.compareBoundaryPoints(0,r.cloneRange())===0,"surround");
    sel.collapse(b);ok(sel.isCollapsed&&sel.anchorNode===b,"collapse");sel.removeAllRanges();
    throws("IndexSizeError",()=>r.setStart(b,42));"###,
    );
}

#[test]
fn range_capacity() {
    check(
        r###"
    let live=[];for(let i=0;i<256;i++)live.push(new Range());
    throws("QuotaExceededError",()=>new Range());
    live.length=0;for(let i=0;i<2000;i++)document.createRange().selectNode(document.body);
    for(let i=0;i<2000;i++)document.createNodeIterator(document.body).nextNode();"###,
    );
}

#[test]
fn cssom_rule_boundaries_and_errors() {
    check(
        r###"
    let s=new CSSStyleSheet();
    s.replaceSync('a{content:"}"} /* { */ @font-face {font-family: X;src:url("font.woff")} @keyframes spin{from{opacity:0}to{opacity:1}}');
    let list=s.cssRules;ok(list.length===3&&list[1] instanceof CSSFontFaceRule&&list[2].name==="spin","rules");
    ok(list[2].cssRules.length===2 && list[1].style.getPropertyValue("font-family")==="X","descriptors");
    throws("SyntaxError",()=>s.insertRule("a{}b{}"));
    throws("IndexSizeError",()=>s.deleteRule(3));
    throws("QuotaExceededError",()=>s.replaceSync("x".repeat(2097153)));"###,
    );
}

#[test]
fn cssom_keyframes_selectors_and_live_rules() {
    check(
        r###"
    let s=new CSSStyleSheet();
    s.replaceSync('@keyframes "slide name"{from{opacity:0}to{opacity:1}110%{opacity:0}}');
    let rule=s.cssRules[0], frames=rule.cssRules;
    ok(rule.name==="slide name" && frames.length===2,"name");
    let start=rule.findRule("0%");
    ok(start instanceof CSSKeyframeRule && start.type===CSSRule.KEYFRAME_RULE && start.keyText==="0%","start");
    ok(start.parentRule===rule && start.parentStyleSheet===s,"parents");
    start.keyText="from, 25%";
    ok(start.keyText==="0%, 25%" && rule.findRule("from")===null,"rename");
    throws("SyntaxError",()=>{start.keyText="foo"});
    rule.appendRule("100% { opacity:0.5 }");
    rule.appendRule("invalid { color:red }");
    ok(rule.length===3&&rule.findRule("to")===frames[2],"last duplicate");
    rule.deleteRule("to");
    ok(frames.length===2 && rule.findRule("100%")===frames[1],"delete");
    rule.name="none";
    rule.findRule("to").style.opacity="0.75";
    ok(rule.name==="none"&&rule.cssText.includes("0.75"),"mutate");
    "###,
    );
}

#[test]
fn blob_file_and_reader() {
    check(
        r###"
    const src=new Uint8Array([5,65,66,8]);
    const f=new File([src.subarray(1,3),new Blob(["é"]),"\r\nz"],"f",{type:"TEXT/PLAIN",endings:"native",lastModified:81});
    src.fill(0);ok(f.name==="f"&&f.type==="text/plain"&&f.size===6&&f.lastModified===81,"file");
    const r=new FileReader(),log=[];
    for (const t of ["loadstart","progress","load","loadend","abort"])
        r.addEventListener(t,e=>log.push(e.type));
    r.readAsArrayBuffer(f);r.abort();
    r.onload=()=>log.push(r.result);
    r.readAsDataURL(f.slice(0,2,"TEXT/PLAIN"));
    throws("InvalidStateError",()=>r.readAsText(f));
    globalThis.asyncResult=false;
    (async()=>{
        const bytes=await f.bytes();bytes.fill(0);
        const t=await f.text(), z=await f.slice(-1).arrayBuffer();
        globalThis.asyncResult=[log.join(),t,new Uint8Array(z)[0],r.readyState].join("|");
        if(asyncResult==="abort,loadend,loadstart,progress,load,data:text/plain;base64,QUI=,loadend|ABé\nz|122|2")
            globalThis.asyncResult=true;
    })().catch(e=>globalThis.asyncResult=e.message);"###,
    );
}

#[test]
fn data_of_several_megabytes_is_read_streamed_and_cloned() {
    check(
        r###"globalThis.asyncResult=false;(async()=>{
        const text="0123456789abcdef".repeat(200000), blob=new Blob([text]);
        const n=text.length;
        ok(blob.size===n&&(await blob.text())===text,"blob");
        ok(atob(btoa(text))===text,"base64");
        ok(new TextDecoder().decode(new TextEncoder().encode(text))===text,"encoding");
        const read=async stream=>{
            const reader=stream.getReader();let size=0,parts=0;
            for(;;){const p=await reader.read();if(p.done)break;size+=p.value.length;++parts;
                ok(p.value[0]===48,"starts at a multiple of 16")}
            ok(parts>1,"in parts");return size;
        };
        ok(await read(blob.stream())===n,"blob stream");
        ok(structuredClone(text)===text,"cloned text");
        const rows=Array.from({length:20000},(_,i)=>({id:i,name:"row "+i})), same=structuredClone({rows,blob});
        ok(same.rows.length===20000&&same.rows[19999].name==="row 19999","cloned rows");
        ok(same.blob.size===n,"cloned blob");
        ok(structuredClone(new Map(rows.map(r=>[r.id,r]))).get(7).name==="row 7","cloned map");
        globalThis.asyncResult=true;
    })().catch(e=>globalThis.asyncResult=e.message);"###,
    );
}

#[test]
fn blob_budget_limits() {
    check(
        r###"
    const block=new ArrayBuffer(16777216);
    throws("QuotaExceededError",()=>new Blob([block,"a"]));
    const hold=[];for(let i=0;i<4;i++)hold.push(new Blob([block]));
    throws("QuotaExceededError",()=>new Blob(["a"]));"###,
    );
}

#[test]
fn custom_elements_upgrade_and_lifecycle() {
    check(
        r###"
    const ce=customElements, log=[];
    const existing=d.createElement("x-probe");
    existing.setAttribute("data-v","1");m.append(existing);
    ok(!existing.matches(":defined")&&m.matches(":defined"),"pending state");
    class X extends HTMLElement{
        static get observedAttributes(){return ["data-v"]}
        constructor(){super();log.push(this.localName)}
        connectedCallback(){log.push("+")}
        disconnectedCallback(){log.push("-")}
        attributeChangedCallback(k,a,b){log.push(k+":"+a+":"+b)}
        adoptedCallback(from,to){log.push("moved:"+(from===d)+":"+(to===this.ownerDocument))}
    }
    globalThis.asyncResult=false;
    const pending=ce.whenDefined("x-probe");ok(ce.whenDefined("x-probe")===pending,"pending");
    pending.then(c=>globalThis.asyncResult=c===X);
    ce.define("x-probe",X);
    ok(ce.get("x-probe")===X&&ce.getName(X)==="x-probe","registration");
    ok(existing instanceof X&&existing.matches(":defined"),"upgrade");
    existing.dataset.v="2";existing.removeAttribute("data-v");
    b.append(existing);existing.remove();
    ok(log.join()==="x-probe,data-v:null:1,+,data-v:1:2,data-v:2:null,-,+,-",log);
    const y=d.createElement("x-probe"), z=new X();
    ok(y instanceof X && z.tagName==="X-PROBE" && z instanceof HTMLElement,"construct");
    m.append(y);
    let other=new DOMParser().parseFromString("<p>A</p>","text/html");
    log.length=0;other.adoptNode(y);y.dataset.v="3";
    ok(log.join()==="-,moved:true:true,data-v:null:3",log);
    throws("SyntaxError",()=>ce.define("font-face",class extends HTMLElement{}));
    throws("NotSupportedError",()=>ce.define("y-probe",X));
    throws("TypeError",()=>new HTMLElement());"###,
    );
}

#[test]
fn detached_upgrades_and_failed_constructors() {
    check(
        r###"
    const box=d.createElement("div");box.innerHTML="<x-once></x-once><x-bad></x-bad>";
    let calls=0;
    class X extends HTMLElement {connectedCallback(){this.id="seen"}}
    customElements.define("x-once",X);
    customElements.define("x-bad",class extends HTMLElement{constructor(){super();calls++;throw Error("fail")}});
    ok(!(box.firstChild instanceof X),"detached");
    customElements.upgrade(box);customElements.upgrade(box);
    ok(box.firstChild instanceof X && calls===1 && !box.lastChild.matches(":defined"),"manual");
    m.append(box);ok(box.firstChild.id==="seen"&&calls===1,"connected");
    const c=box.cloneNode(true);ok(c.firstChild instanceof X,"clone");"###,
    );
}

#[test]
fn reaction_and_idle_limits() {
    check(
        r###"
    let count=0;
    class Recursive extends HTMLElement {
        static get observedAttributes(){return ["level"]}
        attributeChangedCallback(){this.setAttribute("level",++count)}
    }
    customElements.define("x-recursive",Recursive);
    const el=d.createElement("x-recursive");
    el.setAttribute("level","0");
    ok(count>12&&count<=100,"reaction depth");
    const id=requestIdleCallback(()=>{});
    for(let i=1;i<4096;i++)requestIdleCallback(()=>{});
    throws("QuotaExceededError",()=>requestIdleCallback(()=>{}));
    cancelIdleCallback(id);requestIdleCallback(()=>{});"###,
    );
}

#[test]
fn reader_label_and_reentrant_load() {
    check(
        r###"
    const reader=new FileReader(),f=new Blob([new Uint8Array([0xe9])]),log=[];
    globalThis.asyncResult=false;
    reader.onloadstart=e=>log.push(e.type);
    reader.onprogress=e=>log.push(e instanceof ProgressEvent && e.loaded===1 && e.total===1);
    reader.onload=()=>{
        if(typeof reader.result==="string"){
            log.push(reader.result);reader.readAsArrayBuffer(f);
        }else log.push(new Uint8Array(reader.result)[0]);
    };
    reader.onloadend=()=>globalThis.asyncResult=log.join()==="loadstart,true,é,loadstart,true,233" || log.join();
    reader.readAsText(f,"windows-1252");"###,
    );
}

#[test]
fn stream_flow_tee_iteration_and_backpressure() {
    check(
        r###"
    globalThis.asyncResult=false;
    (async()=>{
        const log=[],stream=new ReadableStream({start(c){c.enqueue("A");c.enqueue("B");c.close()}});
        const [left,right]=stream.tee();
        const copy=left.pipeThrough(new TransformStream({transform(v,c){c.enqueue(v+v)},flush(c){c.enqueue("!")}}));
        await copy.pipeTo(new WritableStream({write(v){log.push(v)},close(){log.push("end")}}));
        for await(const part of right)log.push(part);
        const w=new WritableStream({write(v){log.push(v)}}).getWriter();
        const p=w.write("q");log.push(w.desiredSize);await w.ready;await p;await w.close();
        globalThis.asyncResult=log.join()==="AA,BB,!,end,A,B,0,q"||log.join();
    })().catch(e=>globalThis.asyncResult=e.name+":"+e.message);"###,
    );
}

#[test]
fn stream_cancel_error_limits_and_encoding() {
    check(
        r###"
    globalThis.asyncResult=false;
    (async()=>{
        let reason;
        const r=new ReadableStream({pull(c){c.enqueue(3)},cancel(e){reason=e}},{highWaterMark:0}).getReader();
        const first=await r.read();await r.cancel("bye");
        let source;
        const limited=new ReadableStream({start(c){source=c}});
        throws("QuotaExceededError",()=>source.enqueue(new Uint8Array(33554433)));
        const bytes=new ReadableStream({start(c){c.enqueue(new Uint8Array([0xc3]));c.enqueue(new Uint8Array([0xa9]));c.close()}});
        const encoded=bytes.pipeThrough(new TextDecoderStream()).pipeThrough(new TextEncoderStream());
        const piece=await encoded.getReader().read();
        const blob=await new Blob(["hi"]).stream().getReader().read();
        const t=[reason,first.value,piece.value.join("/"),blob.value.join("/")].join();
        globalThis.asyncResult=t==="bye,3,195/169,104/105"||t;
    })().catch(e=>globalThis.asyncResult=e.name+":"+e.message);"###,
    );
}

#[test]
fn canvas_paths_pixels_and_limits() {
    check(
        r###"
    let el=d.createElement("canvas"), c=el.getContext("2d");
    ok(c===el.getContext("2d") && el.width===300 && el.height===150,"defaults");
    let alpha=(x,y)=>c.getImageData(x,y,1,1).data[3];
    c.beginPath();c.rect(0,0,20,20);c.rect(5,5,10,10);c.fill("evenodd");
    ok(alpha(1,1)===255 && !alpha(8,8),"hole");
    c.beginPath();c.arc(60,20,12,0,Math.PI*2);c.fill();
    ok(alpha(60,20)===255 && !alpha(60,35),"arc");
    c.beginPath();c.moveTo(10,60);c.bezierCurveTo(20,60,30,60,40,60);
    c.quadraticCurveTo(60,60,80,60);c.setLineDash([10,10]);c.lineWidth=4;c.stroke();
    ok(alpha(15,60)===255 && !alpha(25,60),"dashes");
    throws("IndexSizeError",()=>c.arc(0,0,-1,0,Math.PI));
    throws("QuotaExceededError",()=>c.getImageData(0,0,16384,16384));
    throws("QuotaExceededError",()=>{for(let i=0;i<65;i++)c.save()});
    el.height=150;ok(!alpha(1,1) && c.getLineDash().length===0,"reset");
    "###,
    );
}

#[test]
fn canvas_paths_and_clips_keep_their_points_and_their_state() {
    check(
        r###"
    let el=d.createElement("canvas"), c=el.getContext("2d");
    let alpha=(x,y)=>c.getImageData(x,y,1,1).data[3];
    let clear=()=>{c.resetTransform();c.clearRect(0,0,300,150)};
    // A point is mapped when it is added, and a path outlives the change of the matrix.
    c.translate(100,0);c.rect(0,0,10,10);c.resetTransform();c.fill();
    ok(alpha(105,5)===255 && !alpha(5,5),"mapped once");clear();
    // A path of its own is mapped when it is drawn, each time anew.
    let p=new Path2D("M0 0h10v10h-10z");
    c.translate(50,0);c.fill(p);c.translate(50,0);c.fill(p);
    ok(alpha(55,5)===255 && alpha(105,5)===255 && !alpha(5,5),"Path2D follows the matrix");clear();
    // Adding to a path that has been drawn draws the addition too.
    p.rect(20,0,10,10);c.fill(p);p.addPath(p,{e:100});c.fill(p);
    ok(alpha(25,5)===255 && alpha(125,5)===255,"grown path");clear();
    // A restored state has its own clip back, whatever was drawn in between.
    c.save();c.beginPath();c.rect(0,0,20,20);c.clip();
    c.save();c.beginPath();c.rect(10,0,20,20);c.clip();c.fillRect(0,0,300,150);
    ok(!alpha(5,5) && alpha(15,5)===255 && !alpha(25,5),"both clips");
    c.restore();c.fillRect(0,0,300,150);
    ok(alpha(5,5)===255 && !alpha(25,5),"outer clip");
    c.restore();c.fillRect(0,0,300,150);ok(alpha(25,5)===255,"no clip");clear();
    // An empty clip lets nothing through.
    c.save();c.beginPath();c.clip();c.fillRect(0,0,300,150);c.restore();ok(!alpha(5,5),"empty clip");
    c.save();
    throws("QuotaExceededError",()=>{for(let i=0;i<33;i++){c.beginPath();c.rect(0,0,9,9);c.clip()}});
    c.restore();
    // The part of an image that is outside it draws nothing.
    let source=d.createElement("canvas");source.width=source.height=10;
    let s=source.getContext("2d");s.fillRect(0,0,10,10);
    c.drawImage(source,5,5,10,10,100,100,20,20);
    ok(alpha(105,105)===255 && !alpha(115,115) && !alpha(99,105),"part of an image");clear();
    // arcTo without a length to round is a line, and without a point it only moves.
    c.beginPath();c.arcTo(10,10,20,20,5);c.lineTo(40,10);c.lineTo(40,40);c.fill();
    ok(alpha(35,20)===255,"arcTo");
    ok(c.isPointInPath(35,20) && !c.isPointInPath(200,20),"point in path");
    // A grid of dots is one path of many arcs.
    c.beginPath();
    for(let i=0;i<3000;i++){const x=2+i%60*5,y=2+(i/60|0)*3;c.moveTo(x+1,y);c.arc(x,y,1,0,7)}
    clear();c.fill();ok(alpha(2,2)>100 && alpha(297,149)>100 && !alpha(4,2),"dots");
    let whole=new Path2D;whole.rect(0,0,1,1);
    throws("QuotaExceededError",()=>{for(let i=0;i<16;i++)whole.addPath(whole)});
    "###,
    );
}

/// Paths live outside the script heap: what the page dropped is collected at their limit, and
/// what it keeps is refused past it.
#[test]
fn canvas_paths_have_a_budget_of_their_own() {
    check(
        r###"
    let big=()=>{const p=new Path2D();for(let i=0;i<15;i++)p.arc(0,0,99999,0,7);return p};
    const one=big();
    let copy=()=>new Path2D(one);
    for(let i=0;i<400;i++)copy();
    const kept=[];
    throws("QuotaExceededError",()=>{for(let i=0;i<400;i++)kept.push(copy())});
    ok(kept.length>200,"most of them fit");
    kept.length=0;copy();
    "###,
    );
}

#[test]
fn stream_transform_waits_for_demand_and_strategy_does_not_receive_the_queue() {
    check(
        r###"
    globalThis.asyncResult=false;
    (async()=>{
        let moved=0,receiver;
        const t=new TransformStream({transform(chunk,c){moved++;c.enqueue(chunk)}});
        const writer=t.writable.getWriter();
        const p=writer.write(5);
        await Promise.resolve();await Promise.resolve();await Promise.resolve();
        ok(moved===0,"premature write");
        const r=t.readable.getReader();
        ok((await r.read()).value===5 && moved===1,"demand");
        await p;await writer.close();
        const input=new ReadableStream({start(c){c.enqueue(2);c.close()}},{size(){"use strict";receiver=this;return 0}});
        ok(receiver===undefined,"private queue");
        try{await input.pipeTo({})}catch{}
        globalThis.asyncResult=!input.locked;
    })().catch(e=>globalThis.asyncResult=e.name+":"+e.message);"###,
    );
}

#[test]
fn validity_flags_and_form_elements() {
    check(
        r###"
    m.innerHTML='<form><fieldset><input required pattern="[a-z]{3}"><textarea minlength=3></textarea><select required><option value="">pick</option></select></fieldset></form>';
    const f=m.firstChild,i=f.querySelector("input"),t=f.querySelector("textarea"),sel=f.querySelector("select"),s=i.validity;
    ok(s instanceof ValidityState && s.valueMissing && !f.checkValidity() && f.matches(":invalid"),"missing");
    i.value="abc";ok(s.valid && i.matches(":valid"),"pattern pass");
    i.value="a1";ok(s.patternMismatch,"pattern");
    i.type="number";i.min="4";i.max="10";i.step="2";i.value="5";ok(s.stepMismatch,"step");
    i.value="0";ok(s.rangeUnderflow,"min");i.value="20";ok(s.rangeOverflow,"max");
    i.type="email";i.value="wrong";ok(s.typeMismatch,"email");
    i.type="url";ok(s.typeMismatch,"url");
    t.value="aa";ok(t.validity.tooShort,"short");
    t.setCustomValidity("fix");ok(t.validationMessage==="fix"&&t.validity.customError,"custom");
    ok(sel.validity.valueMissing,"placeholder");
    f.firstChild.disabled=true;ok(f.checkValidity()&&!i.willValidate,"disabled");
    "###,
    );
}
#[test]
fn internals_association_and_validity() {
    check(
        r###"
    const calls=[];
    m.innerHTML='<form id=f><x-amount name=amt></x-amount></form>';
    class Amount extends HTMLElement {
        static formAssociated=true;
        constructor(){super();this.ctl=this.attachInternals()}
        formAssociatedCallback(f){calls.push(f?.id??"-")}
        formDisabledCallback(v){calls.push(v)}
        formResetCallback(){calls.push("reset")}
    }
    customElements.define("x-amount",Amount);
    const f=m.firstChild,x=f.firstChild,c=x.ctl;
    ok(c instanceof ElementInternals && c.form===f && f.elements[0]===x,"owner");
    c.setFormValue("23");c.setValidity({valueMissing:true},"amount needed");
    ok(!f.checkValidity() && c.validity.valueMissing && x.matches(":invalid"),"validity");
    c.setValidity({});c.states.add("chosen");
    ok(x.matches(":state(chosen)") && f.checkValidity(),"state");
    x.setAttribute("disabled","");x.removeAttribute("disabled");f.reset();x.remove();
    ok(calls.join()==="f,true,false,reset,-","callbacks "+calls);
    "###,
    );
}

/// Only changes that can matter are looked at, so each kind of them is here.
#[test]
fn a_form_associated_element_hears_of_every_change_of_its_owner() {
    check(
        r###"
    {let calls=[];
    class Field extends HTMLElement {
        static formAssociated=true;
        formAssociatedCallback(f){calls.push(f?.className??"-")}
        formDisabledCallback(v){calls.push(v)}
    }
    customElements.define("x-field",Field);
    const said=(want,what)=>{ok(calls.join()===want,what+": "+calls);calls=[]};
    m.innerHTML='<div><x-field></x-field></div><form class=a id=a></form><form class=b></form>';
    const [box,a,b]=m.children,x=box.firstChild;
    said("","no form");
    a.append(box);said("a","moved with its parent");
    b.append(box);said("b","from form to form");
    x.setAttribute("form","a");said("a","named");
    b.id="a";a.removeAttribute("id");said("b","an id moved");
    b.removeAttribute("id");said("-","no such form");
    const c=document.createElement("form");c.className="c";c.id="a";
    m.prepend(c);said("c","a form came");
    const p=document.createElement("p");p.id="a";
    c.before(p);said("-","another element has the id");
    p.remove();said("c","and went");
    c.remove();said("-","the form went");
    x.removeAttribute("form");said("b","its ancestor again");
    const set=document.createElement("fieldset"),legend=document.createElement("legend");
    b.append(set);set.append(box);said("","a fieldset");
    set.disabled=true;said("true","disabled");
    set.append(legend);legend.append(box);said("false","in the legend");
    const first=document.createElement("legend");
    set.prepend(first);said("true","in the second legend");
    first.remove();said("false","in the first");
    x.toggleAttribute("disabled");said("true","itself");
    box.title="t";box.className="k";b.append(document.createElement("i"));said("","nothing");
    x.remove();said("-","out of the tree")}
    "###,
    );
}

/// Element wrappers are weak, so a `<style>` the page holds no reference to gets a new wrapper
/// after a collection. Its sheet and the rules' materialized styles stay the same.
#[test]
fn a_sheet_outlives_a_collection_of_its_owner_wrapper() {
    std::thread::Builder::new().stack_size(128<<20).spawn(||{
        let d=lode_html::parse_document("<!doctype html><style>p { color: red }</style><p>x").document;
        let mut c=JsContext::new(Limits::default());
        c.attach_document(Rc::new(RefCell::new(d))).unwrap();
        c.eval("(()=>{const s=document.styleSheets[0]; s.cssRules[0].style.color; s.mark=1; return true})()").unwrap();
        c.collect_garbage();
        let got=c.eval("(()=>{const t=document.styleSheets[0]; return \
            String([t.mark, t.cssRules[0].cssText, \
                document.querySelector('style').sheet===t])})()").unwrap();
        assert_eq!(got, Value::String("1,p { color: red; },true".into()));
        // A removed owner leaves the document's sheets and stops being held.
        let gone=c.eval("document.querySelector('style').remove(); \
            String([document.styleSheets.length, document.querySelector('style')])").unwrap();
        assert_eq!(gone, Value::String("0,".into()));
    }).unwrap().join().unwrap();
}

#[test]
fn a_reconnected_stylesheet_owner_is_held_again_after_a_sweep() {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(|| {
            let d = lode_html::parse_document("<!doctype html><style>p{color:red}</style><p>x")
                .document;
            let mut c = JsContext::new(Limits::default());
            c.attach_document(Rc::new(RefCell::new(d))).unwrap();
            c.eval(
                r#"(()=>{
            const node=document.querySelector('style');
            node.id='retained';node.sheet.mark=23;
            node.remove();
            for(let i=0;i<20;i++){
                const other=document.createElement('style');document.head.append(other);other.sheet;
            }
            document.head.append(node);
            // Inserted again, the element has a new sheet, as in browsers.
            if(node.sheet.mark!==undefined)throw Error('identity');
            node.sheet.mark=23;
            return true;
        })()"#,
            )
            .unwrap();
            c.collect_garbage();
            let got = c
                .eval("String(document.getElementById('retained').sheet.mark)")
                .unwrap();
            assert_eq!(got, Value::String("23".into()));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn registry_methods_need_the_real_receiver_and_when_defined_uses_intrinsic_promises() {
    check(
        r###"
        const ce=customElements, fake=Object.create(CustomElementRegistry.prototype);
        class Box extends HTMLElement {}
        throws("TypeError",()=>ce.define.call(fake,"x-stolen",Box));
        throws("TypeError",()=>ce.upgrade.call(fake,d));
        throws("TypeError",()=>fake.get("x-box"));
        throws("TypeError",()=>fake.getName(Box));
        ok(!ce.get("x-stolen"),"no stolen registration");
        ce.define("x-box",Box);
        const resolve=Promise.resolve, reject=Promise.reject;
        Promise.resolve=Promise.reject=()=>{throw Error("replaced operation")};
        let count=0;
        globalThis.asyncResult=false;
        try {
            fake.whenDefined("x-box").catch(e=>{if(e.name==="TypeError")count++});
            ce.whenDefined("x-box").then(ctor=>{if(ctor===Box)count++});
            ce.whenDefined("invalid").catch(e=>{if(e.name==="SyntaxError")count++});
        } finally {
            Promise.resolve=resolve; Promise.reject=reject;
        }
        resolve.call(Promise).then(()=>{globalThis.asyncResult=count===3});
    "###,
    );
}

#[test]
fn registration_and_construction_keep_the_original_dom_operations() {
    check(
        r###"
        const base=HTMLElement, create=d.createElement.bind(d), before=create("x-entry");
        m.appendChild(before);
        class Entry extends base {
            constructor(){super();this.works=true}
        }
        const hit=()=>{throw Error("page method")};
        Document.prototype.createElement=hit;
        Node.prototype.cloneNode=hit;
        Reflect.construct=hit;
        globalThis.HTMLElement=hit;
        const registry=customElements;
        registry.define("x-entry",Entry);
        ok(before.works&&before instanceof Entry,"upgraded");
        ok(create("x-entry").works&&new Entry().works,"constructed");
        ok(HTMLElement===hit && d.createElement===hit && before.cloneNode===hit,"page replacements kept");
    "###,
    );
}

#[test]
fn transfer_items_keep_identity_ignore_page_indices_and_do_not_reconnect() {
    check(
        r###"
        const t=new DataTransfer(), list=t.items, first=list.add("a","text/plain");
        const other=list.add("b","text/html");
        ok(first===list[0]&&other===list[1],"stable across additions");
        const trap=()=>{throw Error("unexpected lookup")};
        Object.defineProperty(list,"length",{get:trap});
        Object.defineProperty(first,"type",{get:trap});
        t.clearData=trap;
        list.remove(0);
        ok(!t.getData("text")&&t.getData("text/html")==="b"&&list[0]===other,"private removal");
        list.add("next","text/plain");
        globalThis.asyncResult=true;
        first.getAsString(()=>globalThis.asyncResult=false);
        list.clear();
        ok(t.types.length===0,"clear");
        throws("TypeError",()=>new DataTransferItem(t,"text/plain"));
        throws("TypeError",()=>new DataTransferItemList(t));
        throws("TypeError",()=>DataTransferItemList.prototype.clear.call(other));
        throws("TypeError",()=>DataTransfer.prototype.getData.call(list,"text"));
    "###,
    );
}
#[test]
fn transfer_item_reads_keep_the_captured_value_and_original_job_queue() {
    check(
        r###"
        const t=new DataTransfer(), l=t.items;
        const item=l.add("old","text/plain");
        globalThis.asyncResult=false;
        globalThis.queueMicrotask=()=>{throw Error("page job")};
        item.getAsString(v=>{globalThis.asyncResult=v==="old"});
        l.clear();l.add("new","text/plain");
    "###,
    );
}

#[test]
fn touch_fields_are_read_once_and_lists_have_a_private_brand() {
    check(
        r###"
        let reads=0;
        const p=new Touch({get target(){reads++;return a},get identifier(){reads++;return 13},get force(){reads++;return .5}});
        ok(reads===3&&p.identifier===13&&p.target===a&&p.force===.5,"single reads");
        const list=new TouchList(new Set([p]));
        ok(list.item(0)===p&&list.item(1)===null&&[...list][0]===p&&Object.isFrozen(list),"list");
        throws("TypeError",()=>TouchList.prototype.item.call(p,0));
        throws("TypeError",()=>new TouchList([Object.create(Touch.prototype)]));
        Object.defineProperty(TouchList.prototype,1,{value:p});
        ok(list.item(1)===null,"out-of-bounds");
        throws("QuotaExceededError",()=>new TouchList(Array(17).fill(p)));
        ok(new TouchList(Array(16).fill(p)).length===16,"limit");
        let e=new TouchEvent("touchstart",{touches:list,changedTouches:[p],ctrlKey:true});
        ok(e instanceof UIEvent&&e.touches.item(0)===p&&e.ctrlKey&&!e.isTrusted,"synthetic");
    "###,
    );
}

#[test]
fn synthetic_rejections_do_not_read_the_promise_twice() {
    check(
        r###"
        let calls=0;
        const p=Promise.resolve("ok"), ev=new PromiseRejectionEvent("fake",{
            get promise(){if(++calls>1)throw Error("read twice");return p},reason:a
        });
        ok(ev.promise===p&&ev.reason===a&&ev instanceof PromiseRejectionEvent&&!ev.isTrusted,"synthetic");
        throws("TypeError",()=>new PromiseRejectionEvent("fake",{}));
    "###,
    );
}

#[test]
fn dialog_operations_require_an_actual_dialog() {
    check(
        r###"
        const proto=HTMLDialogElement.prototype;
        throws("TypeError",()=>proto.show.call(a));
        throws("TypeError",()=>proto.showModal.call(a));
        throws("TypeError",()=>proto.requestClose.call(a));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(proto,"returnValue").set.call(a,"no"));
        ok(!a.hasAttribute("open"),"unrelated element");
        const dialog=d.createElement("dialog");
        throws("InvalidStateError",()=>dialog.showModal());
    "###,
    );
}

#[test]
fn aria_references_do_not_survive_author_attribute_writes() {
    check(
        r###"
        m.ariaControlsElements=[a,b];
        m.ariaActiveDescendantElement=a;
        m.setAttribute("ARIA-CONTROLS","");
        ok(m.ariaControlsElements.length===0,"same-value attribute write");
        ok(m.ariaActiveDescendantElement===a,"unrelated reference intact");
        m.removeAttribute("aria-activedescendant");
        m.setAttribute("aria-activedescendant","");
        ok(m.ariaActiveDescendantElement===null,"remove and reinsert");
        m.ariaLabelledByElements=[a];
        ok(m.attributes.getNamedItem("aria-labelledby").value==="","empty attribute");
        m.ariaLabelledBy="";
        ok(m.ariaLabelledByElements.length===0,"reflected string write");
        m.ariaControlsElements=[b];
        throws("QuotaExceededError",()=>{m.ariaControlsElements=Array(257).fill(a)});
        ok(m.ariaControlsElements[0]===b,"oversize write is atomic");
        m.setAttribute("aria-controls","a b");
        ok(m.ariaControlsElements[0]===a&&m.ariaControlsElements[1]===b,"id fallback");
        class X extends HTMLElement{constructor(){super();this.i=this.attachInternals()}}
        customElements.define("x-refs",X);
        let x=d.createElement("x-refs");m.append(x);
        x.ariaControlsElements=[b];x.i.ariaControlsElements=[a];
        x.setAttribute("aria-controls","");
        ok(!x.ariaControlsElements.length&&x.i.ariaControlsElements[0]===a,"independent defaults");
        x.i.ariaControls="";
        ok(!x.i.ariaControlsElements.length,"default was cleared");
    "###,
    );
}
#[test]
fn aria_weak_targets_are_not_pinned_by_a_live_source() {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(|| {
            let d = lode_html::parse_document("<!doctype html><body><main></main>").document;
            let doc = Rc::new(RefCell::new(d));
            let mut js = JsContext::new(Limits::default());
            js.attach_document(doc.clone()).unwrap();
            js.eval(
                r#"const source=document.querySelector("main");(()=>{
            const t=document.createElement("i");
            source.append(t);source.ariaControlsElements=[t];
            t.remove();
        })();true"#,
            )
            .unwrap();
            js.collect_garbage();
            doc.borrow_mut().collect();
            assert_eq!(js.tracked_wrappers(), 2, "only document and source");
            assert_eq!(
                js.eval(
                    "source.append(document.createElement('i'));source.ariaControlsElements.length"
                ),
                Ok(Value::Number(0.))
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn validation_reflections_use_original_attributes_and_convert_lengths_once() {
    check(
        r###"
        m.innerHTML='<form><input><textarea></textarea><button>Send</button></form>';
        const f=m.firstChild,i=f.firstChild,button=f.lastChild,t=i.nextSibling;
        function trap(){throw Error("unexpected attribute hook")}
        Element.prototype.toggleAttribute=Element.prototype.setAttribute=trap;
        let reads=0;
        i.minLength={valueOf(){reads++;return reads===1?3:12}};
        ok(i.minLength===3&&reads===1,"read once");
        i.min=1;i.max=6;i.step=2;i.pattern="foo";t.maxLength=8;
        f.noValidate=true;button.formNoValidate=true;i.formNoValidate=true;
        ok(f.hasAttribute("novalidate")&&button.formNoValidate&&i.formNoValidate,"boolean");
        ok(i.min==="1"&&i.max==="6"&&i.step==="2"&&i.pattern==="foo"&&t.maxLength===8,"strings");
        throws("IndexSizeError",()=>{t.maxLength=-1});
        ok(t.maxLength===8,"unchanged");
        m.innerHTML='<textarea minlength="" maxlength="1e3"></textarea>';
        ok(m.firstChild.minLength===-1 && m.firstChild.maxLength===-1,"invalid lengths");
    "###,
    );
}

#[test]
fn validation_members_reject_an_unrelated_receiver_before_dispatch() {
    check(
        r###"
        const proto=HTMLInputElement.prototype,btn=d.createElement("button");
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(proto,"validity").get.call(btn));
        throws("TypeError",()=>proto.setCustomValidity.call(a,"x"));
        throws("TypeError",()=>proto.checkValidity.call(a));
        throws("TypeError",()=>HTMLFormElement.prototype.reportValidity.call(btn));
        ok(btn.validity.valid,"unchanged");
    "###,
    );
}

#[test]
fn validation_uses_one_private_snapshot_even_if_the_collection_is_changed() {
    check(
        r###"
        m.innerHTML='<form><input required><input required></form>';
        const f=m.firstChild,first=f.firstChild,last=f.lastChild;
        let hits="",calls=0;
        Object.defineProperty(HTMLCollection.prototype,"length",{configurable:true,get(){calls++;return 0}});
        first.addEventListener("invalid",()=>{
            hits+="1";
            ok(!f.checkValidity(),"recursive check");
            const extra=d.createElement("input");extra.required=true;f.append(extra);
            extra.addEventListener("invalid",()=>{hits+="3"});
        },{once:true});
        last.addEventListener("invalid",()=>{hits+="2"});
        ok(!f.checkValidity()&&hits==="12"&&!calls,"original controls");
        ok(!f.checkValidity()&&hits==="1223"&&!calls,"new snapshot");
    "###,
    );
}

#[test]
fn form_reset_and_output_use_original_node_operations() {
    check(
        r###"
        m.innerHTML='<form><output>base</output><input value=one></form>';
        const f=m.firstChild,o=f.firstChild,i=f.lastChild;
        const text=Object.getOwnPropertyDescriptor(Node.prototype,"textContent");
        function trap(){throw Error("replaced operation")}
        Object.defineProperty(Node.prototype,"textContent",{get:trap,set:trap});
        HTMLCollection.prototype[Symbol.iterator]=trap;
        globalThis.String=trap;
        i.value="two";o.value=42;
        ok(text.get.call(o)==="42"&&o.value==="42"&&o.defaultValue==="base","private output");
        o.defaultValue="three";
        f.onreset=e=>e.preventDefault();f.reset();
        ok(i.value==="two"&&o.value==="42","canceled");
        f.onreset=null;f.reset();
        ok(i.value==="one"&&text.get.call(o)==="three"&&o.defaultValue==="three","reset");
    "###,
    );
}

#[test]
fn form_action_and_length_ignore_replaced_url_and_collection_accessors() {
    check(
        r###"
        m.innerHTML='<form><button formaction="https://example.test/submit">Send</button></form>';
        const f=m.firstChild,button=f.firstChild;
        function trap(){throw Error("unexpected lookup")}
        globalThis.URL=trap;
        Object.defineProperty(Node.prototype,"ownerDocument",{get:trap});
        Object.defineProperty(HTMLFormElement.prototype,"elements",{get:trap});
        ok(button.formAction==="https://example.test/submit","target URL");
        ok(f.length===1,"control count");
    "###,
    );
}

#[test]
fn form_control_members_brand_before_converting_arguments() {
    check(
        r###"
        const i=d.createElement("input"),t=d.createElement("textarea"),button=d.createElement("button");
        let calls=0;
        const value={toString(){++calls;return "x"},valueOf(){++calls;return 0}};
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"name").set.call(t,value));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(HTMLButtonElement.prototype,"type").get.call(i));
        throws("TypeError",()=>i.setRangeText.call(t,value));
        throws("TypeError",()=>i.stepUp.call(t,value));
        throws("TypeError",()=>HTMLFormElement.prototype.reset.call(button));
        ok(calls===0&&!t.hasAttribute("name"),"no argument conversion");
    "###,
    );
}

#[test]
fn xml_methods_keep_namespace_and_document_operations_after_page_replacements() {
    check(
        r###"
        function trap(){throw Error("unexpected lookup")}
        const title=Object.getOwnPropertyDescriptor(Document.prototype,"title").get;
        const tag=Object.getOwnPropertyDescriptor(Node.prototype,"nodeName").get;
        const parser=new DOMParser();
        const doc=parser.parseFromString('<p:r xmlns:p="urn:p" p:l="ok" plain="v"/>',"text/xml");
        const el=doc.documentElement;
        Node.prototype.appendChild=Document.prototype.adoptNode=DOMParser.prototype.parseFromString=trap;
        Element.prototype.getAttribute=Element.prototype.getAttributeNames=trap;
        Object.defineProperty(Document.prototype,"title",{set:trap});
        Object.defineProperty(Node.prototype,"nodeName",{get:trap});
        globalThis.DOMParser=globalThis.TypeError=globalThis.String=trap;
        const impl=d.implementation;
        ok(impl===d.implementation&&impl.hasFeature(),"identity");
        ok(el.prefix==="p"&&el.namespaceURI==="urn:p","prefix");
        ok(el.getAttributeNS("urn:p","l")==="ok"&&el.getAttributeNS(null,"plain")==="v","namespace");
        const x=impl.createHTMLDocument("Hello");
        ok(title.call(x)==="Hello","title");
        const dt=impl.createDocumentType("root"),y=impl.createDocument(null,"root",dt);
        ok(y.doctype===dt&&tag.call(y.documentElement)==="root","tree");
        ok(Document.parseHTMLUnsafe("<p>hi").querySelector("p").textContent==="hi","parse");
    "###,
    );
}

#[test]
fn xml_brands_and_namespace_conversion_precede_lookups() {
    check(
        r###"
        const doc=new DOMParser().parseFromString('<r xmlns:p="urn:p" p:a="v"/>',"application/xml");
        const r=doc.documentElement,impl=d.implementation;
        let ns=0,local=0;
        ok(r.getAttributeNS({toString(){ns++;return "urn:p"}},{toString(){local++;return "a"}})==="v","converted");
        ok(ns===1&&local===1,"once");
        throws("TypeError",()=>impl.createDocument.call({},"","root"));
        throws("TypeError",()=>impl.createHTMLDocument.call({},"Title"));
        throws("TypeError",()=>impl.hasFeature.call({}));
        throws("TypeError",()=>XMLSerializer.prototype.serializeToString.call({},r));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(Document.prototype,"contentType").get.call(r));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(Document.prototype,"implementation").get.call(r));
        throws("TypeError",()=>Element.prototype.getAttributeNS.call(d,null,"x"));
    "###,
    );
}

#[test]
fn xml_namespace_scopes_are_case_sensitive_and_default_namespaces_skip_attributes() {
    check(
        r###"
        const doc=new DOMParser().parseFromString('<p:r xmlns:p="urn:p" xmlns="urn:d"><child xmlns:P="urn:P" P:A="up" p:b="low" xml:lang="sv" a="simple"/></p:r>',"text/xml");
        const child=doc.documentElement.firstChild;
        ok(child.lookupNamespaceURI("p")==="urn:p"&&child.lookupNamespaceURI("P")==="urn:P","prefix case");
        ok(child.namespaceURI==="urn:d"&&child.prefix===null,"default");
        ok(child.getAttributeNS("urn:P","A")==="up"&&child.getAttributeNS("urn:p","b")==="low","qualified");
        ok(child.getAttributeNS("urn:p","A")===null&&child.getAttributeNS("urn:P","a")===null,"exact case");
        ok(child.getAttributeNS(null,"a")==="simple"&&child.getAttributeNS("urn:d","a")===null,"unqualified");
        ok(child.getAttributeNS("http://www.w3.org/XML/1998/namespace","lang")==="sv","xml prefix");
        ok(doc.documentElement.getAttributeNS("http://www.w3.org/2000/xmlns/","xmlns")==="urn:d","declaration");
        ok(d.body.lookupNamespaceURI(null)==="http://www.w3.org/1999/xhtml","HTML default");
    "###,
    );
}

#[test]
fn table_edits_use_the_owner_document_and_survive_replaced_collection_members() {
    check(
        r###"
        const doc=d.implementation.createHTMLDocument("Table"),table=doc.createElement("table");
        doc.body.append(table);
        const first=table.insertRow(),cell=first.insertCell(),rows=table.rows;
        ok(first.ownerDocument===doc&&cell.ownerDocument===doc,"owner");
        const last=table.createTFoot().insertRow();
        function trap(){throw Error("unexpected table hook")}
        HTMLCollection.prototype[Symbol.iterator]=Node.prototype.insertBefore=Element.prototype.remove=trap;
        Object.defineProperty(HTMLCollection.prototype,"length",{get:trap});
        Object.defineProperty(HTMLTableElement.prototype,"rows",{get:trap});
        Object.defineProperty(Node.prototype,"firstChild",{get:trap});
        Object.defineProperty(Element.prototype,"localName",{get:trap});
        const head=table.createTHead(),row=head.insertRow(),middle=table.insertRow(1);
        ok(rows[0]===row&&middle.rowIndex===1&&first.rowIndex===2&&last.rowIndex===3,"live order");
        ok(first.sectionRowIndex===1&&cell.cellIndex===0,"positions");
        first.insertCell(0);first.deleteCell(-1);ok(cell.cellIndex===-1,"detached");
        table.deleteRow(0);ok(rows[0]===middle&&row.rowIndex===-1,"delete");
        ok(table.createCaption()===table.caption,"caption");
        table.deleteCaption();ok(!table.caption,"removed");
    "###,
    );
}

#[test]
fn table_setters_cannot_lose_existing_sections_on_invalid_replacements() {
    check(
        r###"
        const t=d.createElement("table"),head=t.createTHead(),foot=t.createTFoot();
        const body=t.createTBody();
        throws("HierarchyRequestError",()=>{t.tHead=body});
        Object.defineProperty(body,"localName",{value:"thead"});
        throws("HierarchyRequestError",()=>{t.tHead=body});
        ok(t.tHead===head&&t.tFoot===foot,"wrong tag");
        const outer=d.createElement("thead");outer.append(t);
        throws("HierarchyRequestError",()=>{t.tHead=outer});
        ok(t.tHead===head&&t.tFoot===foot&&t.parentElement===outer,"cycle");
        let reads=0;
        throws("TypeError",()=>HTMLTableElement.prototype.insertRow.call(body,{valueOf(){reads++;return 0}}));
        ok(!reads,"brand first");
        const row=t.insertRow();row.insertCell();
        throws("TypeError",()=>t.deleteRow());
        throws("TypeError",()=>row.deleteCell());
        ok(row.cells.length===1&&t.rows.length===1,"required index");
    "###,
    );
}

#[test]
fn table_live_positions_share_the_collection_order_without_page_iterators() {
    check(
        r###"
        const t=d.createElement("table"),body=t.createTBody(),tail=t.createTFoot();
        const raw=d.createElement("tr");t.append(raw);
        const first=body.insertRow(),end=tail.insertRow(),direct=t.insertRow(1);
        const header=t.createTHead(),r=header.insertRow();
        const other=d.implementation.createHTMLDocument("elsewhere");
        const foreign=other.createElement("thead");t.tHead=foreign;
        ok(t.tHead===foreign&&foreign.ownerDocument===d&&!header.parentNode,"adopted");
        t.tHead=header;ok(t.tHead===header&&r.parentElement===header,"back");
        const s=d.createElement("select");
        s.innerHTML="<optgroup><option>one</option><option>two</option></optgroup>";
        const opt=s.options[1];
        const trap=()=>{throw Error("unexpected lookup")};
        HTMLCollection.prototype[Symbol.iterator]=Element.prototype.closest=globalThis.parseInt=trap;
        Math.min=Math.max=trap;
        ok(r.rowIndex===0&&first.rowIndex===1&&direct.rowIndex===2&&raw.rowIndex===3&&end.rowIndex===4,"table order");
        ok(first.sectionRowIndex===0&&direct.sectionRowIndex===2,"sections");
        ok(opt.index===1,"option index");
        const cell=direct.insertCell();cell.colSpan=5000;cell.rowSpan=0;
        ok(cell.colSpan===1000&&cell.rowSpan===0,"span");
        const loose=d.createElement("tbody"),detached=loose.insertRow();
        ok(detached.rowIndex===-1&&detached.sectionRowIndex===0,"detached section");
    "###,
    );
}

#[test]
fn image_reflection_and_construction_use_saved_operations_and_owner_urls() {
    check(
        r###"
        const doc=Document.parseHTMLUnsafe('<img src="https://images.test/website/dir/../pic.png">');
        const image=doc.querySelector("img");
        const ctor=HTMLImageElement.prototype;
        function trap(){throw Error("unexpected image hook")}
        Object.defineProperty(ctor,"width",{set:trap});
        Object.defineProperty(Node.prototype,"baseURI",{get:trap});
        Element.prototype.removeAttribute=globalThis.URL=globalThis.parseInt=Math.max=trap;
        const created=new Image(10,11);
        ok(created.getAttribute("width")==="10"&&created.height===11,"dimensions");
        ok(image.src==="https://images.test/website/pic.png","owner base");
        image.crossOrigin="use-credentials";image.crossOrigin=null;
        ok(!image.hasAttribute("crossorigin")&&image.crossOrigin===null,"removed");
        ok(!__lodeImages(),"unauthorized delivery");
    "###,
    );
}

#[test]
fn borrowed_image_methods_and_media_values_check_the_real_receiver() {
    check(
        r###"
        const p=HTMLImageElement.prototype,video=d.createElement("video"),img=d.createElement("img");
        let calls=0;
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(p,"width").set.call(video,{valueOf(){calls++;return 1}}));
        throws("TypeError",()=>p.decode.call(video));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(p,"naturalWidth").get.call(video));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(HTMLVideoElement.prototype,"poster").get.call(img));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype,"volume").set.call(img,.4));
        throws("TypeError",()=>video.load.call(img));
        ok(!calls&&video.volume===1&&!video.error,"no changes");
    "###,
    );
}

#[test]
fn audio_creation_and_error_delivery_keep_the_original_dom_operations() {
    check(
        r###"
        const p=HTMLMediaElement.prototype, v=d.createElement("video");
        function trap(){throw Error("unexpected audio hook")}
        Object.defineProperty(p,"preload",{set:trap});
        Object.defineProperty(p,"src",{set:trap});
        Element.prototype.removeAttribute=globalThis.URL=globalThis.Event=trap;
        const x=new Audio("https://media.test/music");
        ok(x.getAttribute("preload")==="auto"&&x.currentSrc==="https://media.test/music","src");
        v.crossOrigin="anonymous";v.crossOrigin=null;ok(v.crossOrigin===null,"remove");
        let log="";
        x.addEventListener("loadstart",()=>{log+="s";x.load()});
        x.addEventListener("error",()=>{log+="e";x.load()});
        x.load();
        ok(log==="se"&&x.networkState===3&&x.error.code===4,"gated error");
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(MediaError.prototype,"code").get.call({}));
    "###,
    );
}

#[test]
fn links_serialize_like_urls_without_writing_back_on_read() {
    check(
        r###"
        for(const tag of ["a","area"]){
            const link=d.createElement(tag);
            link.setAttribute("href","file://host///a/../b");
            ok(link.href==="file://host///b"&&link.pathname==="///b","empty segments");
            ok(link.getAttribute("href")==="file://host///a/../b","raw href");
            link.pathname="//dir/x";
            ok(link.href==="file://host//dir/x","setter");
            link.href="https://XN--/foo";
            ok(link.href==="https://xn--/foo"&&link.hostname==="xn--","ASCII domain");
            link.href="non-special:opaque  ?x";
            ok(link.href==="non-special:opaque %20?x","opaque space");
            link.setAttribute("HREF","http://example.test/a\ud800b");
            ok(link.href==="http://example.test/a%EF%BF%BDb","surrogate");
            link.href="http://[";
            ok(link.href==="http://["&&link.protocol===":","failure");
        }
    "###,
    );
}

#[test]
fn link_components_keep_temporary_urls_and_text_off_page_prototypes() {
    check(
        r###"
        const one=d.createElement("a"),two=d.createElement("area");
        const trap=()=>{throw Error("unexpected link hook")};
        const read=Object.getOwnPropertyDescriptor(Node.prototype,"textContent").get;
        for(const key of ["origin","href","hostname","port","protocol","username","password","pathname","search","hash"]){
            Object.defineProperty(URL.prototype,key,{get:trap,set:trap});
        }
        Object.defineProperty(Node.prototype,"textContent",{get:trap,set:trap});
        globalThis.URL=globalThis.String=trap;
        for(const link of [one,two]){
            link.href="https://u:p@one.test:444/old?q=2#z";
            ok(link.origin==="https://one.test:444"&&link.username==="u"&&link.password==="p","components");
            link.origin="https://two.test:443";link.pathname="a b";link.search="?x=y";link.hash="hi";
            ok(link.href==="https://u:p@two.test/a%20b?x=y#hi","edits");
            link.text="next";ok(link.text==="next"&&read.call(link)==="next","text");
        }
    "###,
    );
}

#[test]
fn link_token_lists_and_output_reject_borrowed_accessors() {
    check(
        r###"
        const o=d.createElement("output"),link=d.createElement("a"),area=d.createElement("area");
        const get=(p,k)=>Object.getOwnPropertyDescriptor(p,k).get;
        throws("TypeError",()=>get(HTMLAnchorElement.prototype,"relList").call(area));
        throws("TypeError",()=>get(HTMLLinkElement.prototype,"relList").call(link));
        throws("TypeError",()=>get(HTMLOutputElement.prototype,"htmlFor").call(link));
        let reads=0;
        const value={toString(){++reads;return "broken"}};
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(HTMLAnchorElement.prototype,"text").set.call(o,value));
        ok(!reads,"check type first");
        o.htmlFor="a b";link.relList="next";
        ok(o.htmlFor[1]==="b"&&link.relList[0]==="next","separate names");
    "###,
    );
}

#[test]
fn svg_dataset_and_class_tokens_are_independent_of_html_placeholders() {
    check(
        r###"
        const svg=d.createElementNS("http://www.w3.org/2000/svg","svg");
        const trap=()=>{throw Error("unexpected class hook")};
        Object.defineProperty(HTMLElement.prototype,"dataset",{get:trap});
        Element.prototype.getAttribute=Element.prototype.setAttribute=trap;
        svg.dataset.fooBar="x";svg.className.baseVal="alpha";
        svg.classList.add("beta");ok(svg.className.animVal==="alpha beta","live");
        ok(svg.dataset.fooBar==="x"&&svg.dataset===svg.dataset,"dataset");
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(SVGElement.prototype,"className").get.call(a));
    "###,
    );
}

#[test]
fn highlight_registry_checks_brand_before_argument_conversion_and_mutation() {
    check(
        r###"
        const reg=CSS.highlights,hl=new Highlight();
        reg.set("primary",hl);
        const foreign=Object.create(HighlightRegistry.prototype);
        let calls=0;
        const key={toString(){++calls;return "primary"}};
        throws("TypeError",()=>reg.delete.call(foreign,key));
        throws("TypeError",()=>reg.get.call(foreign,key));
        throws("TypeError",()=>reg.set.call(foreign,key,hl));
        throws("TypeError",()=>reg.entries.call(foreign));
        throws("TypeError",()=>reg.clear.call({}));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(HighlightRegistry.prototype,"size").get.call({}));
        ok(!calls&&reg.size===1&&reg.get("primary")===hl,"unchanged");
        reg.clear();
        throws("TypeError",()=>reg.forEach(null));
        throws("TypeError",()=>hl.forEach(42));
    "###,
    );
}

#[test]
fn highlight_iterators_keep_their_aliases_and_original_event_target() {
    check(
        r###"
        let called=0;
        Object.setPrototypeOf(Highlight,function(){called++;throw Error("unexpected parent")});
        class Sub extends Highlight {}
        const range=d.createRange(),hl=new Sub(range),reg=CSS.highlights;
        ok(hl instanceof Sub&&hl instanceof Highlight&&hl instanceof EventTarget,"subclass");
        hl.addEventListener("probe",()=>called++);
        hl.dispatchEvent(new Event("probe"));
        ok(called===1,"real target");
        reg.set("one",hl);
        ok(hl.keys===hl.values&&hl[Symbol.iterator]===hl.values&&reg[Symbol.iterator]===reg.entries,"aliases");
        function trap(){throw Error("replaced iterator")}
        hl.values=reg.entries=trap;
        ok(hl.keys().next().value===range&&hl[Symbol.iterator]().next().value===range,"set");
        const pair=reg[Symbol.iterator]().next().value;
        ok(pair[0]==="one"&&pair[1]===hl,"map");
        let hits=0;
        hl.forEach((v,k,o)=>{if(v===range&&k===range&&o===hl)hits++});
        reg.forEach((v,k,o)=>{if(v===hl&&k==="one"&&o===reg)hits++});
        ok(hits===2,"callback receivers");
    "###,
    );
}

#[test]
fn static_range_reads_each_boundary_once_and_keeps_it_private() {
    check(
        r###"
        let x=0,y=0;
        const init={startContainer:a,startOffset:0,endContainer:a,endOffset:1};
        Object.defineProperty(init,"startOffset",{get(){return x++}});
        Object.defineProperty(init,"endOffset",{get(){return ++y}});
        const fixed=new StaticRange(init);
        ok(fixed.startOffset===0&&fixed.endOffset===1&&x===1&&y===1,"once");
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(StaticRange.prototype,"startOffset").get.call({}));
        const hl=new Highlight(fixed);
        ok(hl.has(fixed)&&hl.size===1,"stored");
    "###,
    );
}

#[test]
fn node_equality_uses_dom_data_and_is_independent_of_public_properties() {
    check(
        r###"
    const x=d.createElement("section"), y=d.createElement("section");
    x.setAttribute("class","c"); x.setAttribute("title","t");
    y.setAttribute("title","t"); y.setAttribute("class","c");
    x.append("one",d.createComment("two")); y.append("one",d.createComment("two"));
    const hostile={get(){throw Error("public getter")}};
    for(const n of [x,y]) for(const k of ["namespaceURI","nodeName","attributes","firstChild"])
        Object.defineProperty(n,k,hostile);
    ok(x.isEqualNode(y)&&!x.isSameNode(y),"order independent attributes");
    y.lastChild.data="three"; ok(!x.isEqualNode(y),"character data");
    y.lastChild.data="two"; y.setAttribute("title","different");
    ok(!x.isEqualNode(y),"attribute value");
    const v=d.implementation.createDocumentType("html","id","x");
    const w=d.implementation.createDocumentType("html","id","y");
    Object.defineProperty(w,"systemId",{value:"x"});
    ok(!w.isEqualNode(v),"actual document type identifiers");
    const parse=s=>new DOMParser().parseFromString(s,"application/xml").documentElement.firstChild;
    const r=parse('<a xmlns="urn:a"><item/></a>'), q=parse('<b xmlns="urn:b"><item/></b>');
    ok(!r.isEqualNode(q),"inherited namespace");
    ok(!a.isEqualNode(null)&&!a.isSameNode(null),"null");
    const id=a.attributes[0];
    ok(id.isSameNode(id)&&!a.isSameNode(id)&&!id.isSameNode(a),"attribute identity");
    const xml=s=>parse('<r xmlns:p="'+s+'"><item p:z="yes"/></r>');
    ok(!xml("urn:a").isEqualNode(xml("urn:b")),"attribute namespaces");
    for(const k of ["isEqualNode","isSameNode","compareDocumentPosition"]){
        throws("TypeError",()=>a[k]());
        throws("TypeError",()=>a[k]({}));
        throws("TypeError",()=>Node.prototype[k].call({},a));
    }
    "###,
    );
}

#[test]
fn document_position_uses_live_tree_order_and_distinct_roots() {
    check(
        r###"
    const c=d.createElement("span"), t=d.createElement("template");
    t.innerHTML="<em><i>x</i></em>"; m.append(t);
    const frag=t.content, inside=frag.firstChild.firstChild;
    ok(inside.getRootNode({composed:true})===frag&&!frag.isConnected&&!inside.isConnected,"template");
    ok(t.getRootNode()===d&&t.isConnected,"host");
    const fresh=d.createElement("section"), inert=d.implementation.createHTMLDocument();
    let hits=0;
    ok(fresh.getRootNode({get composed(){hits++;inert.body.append(inert.adoptNode(fresh));return true}})===inert&&hits===1,"adoption");
    throws("TypeError",()=>c.getRootNode(1));
    const roots=[m,c,inside,new DOMParser().parseFromString("<p>other","text/html").body];
    for(let i=0;i<roots.length;i++)for(let j=i+1;j<roots.length;j++){
        const f=roots[i].compareDocumentPosition(roots[j]),rev=roots[j].compareDocumentPosition(roots[i]);
        ok((f===35||f===37)&&(f^rev)===6&&f===roots[i].compareDocumentPosition(roots[j]),"stable order");
    }
    a.append(c); ok(c.compareDocumentPosition(b)===4&&m.compareDocumentPosition(c)===20,"before");
    m.append(a); ok(c.compareDocumentPosition(b)===2&&c.compareDocumentPosition(m)===10,"after");
    ok(c.compareDocumentPosition(c)===0&&c.isSameNode(c),"same");
    ok(Node.DOCUMENT_POSITION_CONTAINS===8&&c.DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC===32,"flags");
    "###,
    );
}

#[test]
fn native_character_data_edits_use_current_text() {
    check(
        r###"

    const t=a.firstChild;
    t.appendData({toString(){t.data="longer";return "!"}});
    ok(t.data==="longer!","append after reentry");
    ok(t.substringData({valueOf(){t.data="🦦x";return 2}},1)==="x","live offset");
    ok(t.substringData(2,{valueOf(){t.data="XYa";return -1}})==="a","live count");
    t.replaceData(1,1,{toString(){t.data="01234";return "🍊"}});
    ok(t.length===6 && t.data==="0🍊234" && t.substringData(1,1)==="\ud83c","UTF16");
    const r=d.createRange(); r.setStart(t,1); r.setEnd(t,5);
    const tail=t.splitText(3);
    ok(r.startContainer===t && r.endContainer===tail && r.endOffset===2,"range split");
    ok(t.wholeText===tail.wholeText && t.wholeText==="0🍊234","adjacent");
    t.after(d.createComment("!"));
    ok(t.wholeText==="0🍊" && tail.wholeText==="234","comment boundary");
    const temp=d.createTextNode("abc"), detached=d.createRange();
    detached.setStart(temp,2); detached.setEnd(temp,3);
    const rest=temp.splitText(1);
    ok(rest.data==="bc" && detached.endContainer===temp && detached.endOffset===1,"detached");
    const other=new DOMParser().parseFromString("<p/>","text/html");
    tail.insertData(0,{toString(){other.adoptNode(tail);return "A"}});
    ok(tail.ownerDocument===other && tail.nodeValue==="A234","write after adoption");
    tail.nodeValue=undefined;ok(tail.length===0,"nullable nodeValue");
    tail.textContent={toString(){d.adoptNode(tail);return "back"}};
    ok(tail.data==="back" && tail.ownerDocument===d,"textContent after adoption");
    const span=d.createElement("span");
    span.textContent={toString(){other.adoptNode(span);return "there"}};
    ok(span.textContent==="there" && span.ownerDocument===other,"element after adoption");
    t.data="\ud800"; ok(t.data==="\ud800","unpaired surrogate is kept");
    ok(d.createComment("\ud800").data==="\ud800" && d.createTextNode("\udfff").data==="\udfff","new nodes");
    ok(d.createTextNode(null).data==="null" && d.createComment(undefined).data==="undefined","initial DOMString");
    const half=d.createTextNode("🥭"),second=half.splitText(1);
    ok(half.data==="\ud83e" && second.data==="\udd6d","split inside pair");
    "###,
    );
}

#[test]
fn native_character_data_rejects_wrong_receivers_and_missing_arguments() {
    check(
        r###"

    const C=CharacterData.prototype,t=a.firstChild,c=d.createComment("x");
    const bad={valueOf(){throw Error("unexpected conversion")}};
    throws("TypeError",()=>Text.prototype.splitText.call(c,0));
    throws("TypeError",()=>Object.getOwnPropertyDescriptor(Text.prototype,"wholeText").get.call(c));
    throws("TypeError",()=>C.insertData.call(m,bad,"x"));
    throws("TypeError",()=>Object.getOwnPropertyDescriptor(C,"data").set.call(m,"oops"));
    throws("TypeError",()=>Object.getOwnPropertyDescriptor(C,"length").get.call(m));
    throws("TypeError",()=>t.replaceData(bad,0));
    throws("TypeError",()=>t.appendData());
    throws("TypeError",()=>t.substringData(0));
    throws("TypeError",()=>t.splitText());
    throws("TypeError",()=>t.deleteData(0));
    throws("IndexSizeError",()=>t.insertData(-1,"x"));
    throws("IndexSizeError",()=>t.splitText(4));
    ok(m.firstChild===a && t.data==="one" && c.data==="x","no writes");
    c.nodeValue=null; c.insertData(0,"ok");c.deleteData(1,99);
    ok(c.nodeValue==="o" && c.length===1 && m.nodeValue===null,"comment");
    "###,
    );
}

#[test]
fn navigation_lists_follow_the_same_node_after_adoption() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<main></main>","text/html");
    const kids=m.children, nodes=m.childNodes, tags=m.getElementsByTagName("p");
    const classes=m.getElementsByClassName("picked");
    const nested=a.childNodes, first=nested[0];
    a.className="picked";
    ok(classes[0]===a && kids.item(1)===b,"initial");
    other.adoptNode(m);
    ok(m.children===kids && m.childNodes===nodes,"same object");
    ok(kids.namedItem("a")===a && nodes.item(1)===b && nested[0]===first,"adopted identities");
    a.className=""; b.className="picked"; b.remove();
    const p=other.createElement("p");p.id="new";p.className="picked";m.prepend(p);
    ok(kids[0]===p && tags.length===2 && tags[1]===a,"live after move");
    ok(classes[0]===p && classes.length===1 && !(2 in nodes),"updated");
    let values=[];nodes.forEach(n=>values.push(n.id));
    ok(values.join()==="new,a" && [...kids][0]===p,"iteration");
    d.adoptNode(m);p.remove();
    m.append(b);ok(b.ownerDocument===d,"adopted");
    ok(kids.namedItem("b")===b && nodes[1]===b && classes[0]===b,"return trip");
    "###,
    );
}

#[test]
fn control_and_table_lists_follow_adopted_roots() {
    check(
        r###"

    m.innerHTML='<form><select name=pet><option>cat</option><option>dog</option></select><input name=g value=a type=radio checked><input name=g value=b type=radio></form><table><tbody><tr><td>A</td></tr></tbody></table>';
    const f=m.firstChild,s=f.pet,opts=s.options,selected=s.selectedOptions,els=f.elements,g=els.g;
    const table=m.lastChild,rows=table.rows,cells=rows[0].cells,cell=cells[0];
    const other=new DOMParser().parseFromString("<p></p>","text/html");
    other.body.appendChild(other.adoptNode(m));
    ok(s.options===opts && els[0]===s && opts[0]===s.firstChild,"same controls");
    opts.selectedIndex=1;g.value="b";
    ok(selected[0]===s.lastChild && g[1].checked && !g[0].checked,"selection");
    s.length=3;g[0].remove();
    ok(opts.length===3 && opts[2].ownerDocument===other && g.length===1 && els.length===2,"edits");
    table.insertRow();cell.remove();
    ok(rows.length===2 && rows[0]===table.rows[0] && cells.length===0,"table");
    d.adoptNode(m);s.remove(1);
    ok(opts.length===2 && s.options===opts && els[0]===s,"second adoption");
    "###,
    );
}

#[test]
fn live_lookup_argument_conversion_can_adopt_the_root() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<p></p>","text/html"), kids=m.children;
    ok(kids.item({valueOf(){other.adoptNode(m);return 1}})===b,"index after conversion");
    ok(kids.namedItem({toString(){d.adoptNode(m);a.remove();return "a"}})===null,"name after conversion");
    ok(kids.length===1 && kids[0]===b,"updated again");
    "###,
    );
}

#[test]
fn query_results_preserve_identity_across_partial_adoption() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<main></main>","text/html");
    const result=m.querySelectorAll("p");
    const first=a.firstChild; other.adoptNode(b);
    ok(result.length===2 && result[0]===a && result.item(1)===b,"partial identity");
    b.id="changed";
    ok(result[1].ownerDocument===other && result[1].id==="changed","new owner");
    let ids=[];result.forEach(n=>ids.push(n.id));
    ok(ids.join()==="a,changed" && [...result][1]===b,"mixed documents");
    other.adoptNode(a);
    ok(result[0]===a && result[0].firstChild===first,"other root");
    d.adoptNode(b);
    ok(result[1]===b && result[1].ownerDocument===d,"second move");
    "###,
    );
}

#[test]
fn mutation_node_lists_follow_old_nodes_after_adoption() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<main></main>","text/html");
    const ob=new MutationObserver(()=>{});
    ob.observe(m,{childList:true});
    m.replaceChildren();
    const removed=ob.takeRecords()[0].removedNodes;
    other.adoptNode(a); other.adoptNode(b);
    ok(removed.length===2 && removed[0]===a && removed[1]===b,"removed nodes");
    d.adoptNode(a);
    ok(removed[0]===a && removed[1]===b,"repeat");
    "###,
    );
}

#[test]
fn node_list_for_each_keeps_identity_when_a_callback_adopts() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<main></main>","text/html");
    const result=m.querySelectorAll("p");
    let seen=[];
    result.forEach((v,i)=>{if(!i)other.adoptNode(b);seen.push(v)});
    ok(seen[0]===a && seen[1]===b,"updated during iteration");
    "###,
    );
}

#[test]
fn adopting_a_child_enqueues_the_same_node_on_the_source_parent() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<main></main>","text/html");
    const ob=new MutationObserver(()=>{});
    ob.observe(m,{childList:true});
    other.adoptNode(a);
    const rec=ob.takeRecords()[0];
    ok(rec.target===m && rec.nextSibling===b && rec.removedNodes[0]===a,"adopted node identity");
    "###,
    );
}

#[test]
fn mutation_observation_follows_adopted_targets() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<main></main>","text/html");
    const ob=new MutationObserver(()=>{});
    ob.observe(a,{attributes:true,subtree:true,characterData:true,attributeOldValue:true});
    other.adoptNode(m);
    a.setAttribute("data-x","new");a.firstChild.appendData("!");
    const rec=ob.takeRecords();
    ok(rec.length===2 && rec[0].target===a && rec[1].target===a.firstChild,"adopted observer");
    d.adoptNode(a);a.setAttribute("data-x","again");
    const r=ob.takeRecords();ok(r.length===1 && r[0].oldValue==="new","roundtrip");
    "###,
    );
}

#[test]
fn registration_uses_the_document_after_reading_options() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<main></main>","text/html");
    const ob=new MutationObserver(()=>{});
    ob.observe(a,{get attributes(){other.adoptNode(m);return true;}});
    a.title="observed";const r=ob.takeRecords();
    ok(r.length===1 && r[0].target===a,"adoption in options");
    d.adoptNode(m);
    ob.observe(a,{attributeFilter:["id"]});
    a.title="ignored";a.id="changed";
    const next=ob.takeRecords();
    ok(next.length===1 && next[0].attributeName==="id","replace");
    ob.disconnect();a.id="done";ok(!ob.takeRecords().length,"disconnect");
    "###,
    );
}

#[test]
fn mutation_observation_captures_namespace_and_local_name_at_the_write() {
    check(
        r###"
    const all=new MutationObserver(()=>{}), filtered=new MutationObserver(()=>{});
    const element=d.createElementNS("http://www.w3.org/2000/svg","svg");
    all.observe(element,{attributeOldValue:true});
    filtered.observe(element,{attributeFilter:["Key","p:Key","lang"]});
    element.setAttributeNS("urn:a","p:Key","one");
    element.setAttributeNS("urn:a","p:Key","two");
    element.removeAttributeNS("urn:a","Key");
    element.setAttributeNS("urn:b","p:Key","three");
    element.setAttributeNS("http://www.w3.org/XML/1998/namespace","xml:lang","sv");
    element.removeAttributeNS("http://www.w3.org/XML/1998/namespace","lang");
    element.setAttribute("Key","x");
    element.setAttribute("Key","x");
    element.removeAttribute("Key");
    const r=all.takeRecords(), f=filtered.takeRecords();
    ok(r.length===9&&r.slice(0,4).every(v=>v.attributeName==="Key"),"local name");
    ok(r.slice(0,3).every(v=>v.attributeNamespace==="urn:a")&&r[3].attributeNamespace==="urn:b","snapshot");
    ok(r[1].oldValue==="one"&&r[2].oldValue==="two"&&r[3].oldValue===null,"old value");
    ok(r.slice(4,6).every(v=>v.attributeNamespace==="http://www.w3.org/XML/1998/namespace"&&v.attributeName==="lang"),"xml");
    ok(f.length===3&&f.every(v=>v.attributeNamespace===null&&v.attributeName==="Key"),"filter");
    "###,
    );
}

#[test]
fn mutation_observation_spans_multiple_transient_documents() {
    check(
        r###"

    const parse=()=>new DOMParser().parseFromString("<main></main>","text/html");
    const x=parse(),y=parse(),tx=a.firstChild,ty=b.firstChild;
    const ob=new MutationObserver(()=>{});
    ob.observe(m,{subtree:true,characterDataOldValue:true});
    x.adoptNode(a);y.adoptNode(b);
    tx.data="x";ty.data="y";
    y.adoptNode(tx);tx.data="both";
    const rec=ob.takeRecords();
    ok(rec.length===3 && rec[0].target===tx && rec[1].target===ty &&
        rec[2].target===tx && rec[2].oldValue==="x","transient targets");
    ob.disconnect();ty.data="ignored";ok(!ob.takeRecords().length,"disconnect");
    "###,
    );
}

#[test]
fn live_indices_handle_jumps_backtracking_and_mixed_subtrees() {
    check(
        r###"

    m.innerHTML='<a href=x name=x class=x>first</a>text<section><a class=x name=x href=y>second</a><a href=z name=x class=x>third</a></section><!--skip--><a name=x class=x href=w>last</a>';
    function verify(list, label){
        const all=[...list];ok(list.length===all.length,label+" length");
        const indices=[1,2,3,9,0,2,1,1,7,3,4,0,3,42];
        for(let i of indices){
            ok(list[i]===all[i] && list.item(i)===(all[i]||null),label+" "+i);
            ok((i in list)===(i<all.length),label+" has "+i);
        }
    }
    const lists=[m.childNodes,m.children,m.getElementsByClassName("x"),m.getElementsByTagName("*"),
                 m.getElementsByTagName("a"),d.getElementsByName("x"),d.links];
    for(let i=0;i<lists.length;i++)verify(lists[i],"before "+i);
    m.firstElementChild.className="";m.lastElementChild.removeAttribute("href");
    m.querySelector("section").firstElementChild.removeAttribute("name");m.firstChild.remove();
    for(let i=0;i<lists.length;i++)verify(lists[i],"after "+i);
    m.replaceChildren();
    for(let list of lists)verify(list,"empty");
    m.innerHTML="<a class=x href=y name=x></a>";
    for(let list of lists)verify(list,"repopulate");
    "###,
    );
}

#[test]
fn live_indices_resolve_the_root_again_after_argument_conversion() {
    check(
        r###"

    const els=m.children, tags=m.getElementsByTagName("p"),nodes=m.childNodes;
    const doc=new DOMParser().parseFromString("<main></main>","text/html");
    for(let list of [els,tags,nodes])ok(list.length===2 && list[0]===a,"populate cursor");
    const i={valueOf(){doc.adoptNode(m);m.prepend(b);return 1;}};
    ok(tags.item(i)===a && els[1]===a && nodes.item(1)===a,"adopt in argument");
    d.adoptNode(m);b.remove();
    for(let list of [els,tags,nodes])ok(list[0]===a && !(1 in list) && list.length===1,"return");
    "###,
    );
}

#[test]
fn node_list_iteration_reads_the_current_item_until_exhausted() {
    check(
        r###"

    const live=m.childNodes, fixed=m.querySelectorAll("p");
    ok(live.values===live[Symbol.iterator] && fixed.values===fixed[Symbol.iterator],"alias");
    ok(live.keys.length===0 && live.entries.length===0,"arity");
    const keys=live.keys(),entries=live.entries(),values=live.values(),orig=fixed.entries();
    ok(keys.next().value===0 && entries.next().value[1]===a && values.next().value===a,"first");
    a.remove();m.append("text");
    const pair=entries.next().value;
    ok(keys.next().value===1 && pair[0]===1 && pair[1]===m.lastChild &&
        values.next().value===m.lastChild,"after removal");
    m.append(a);ok(entries.next().value[1]===a && values.next().value===a && keys.next().value===2,"append");
    ok(keys.next().done && entries.next().done && values.next().done,"done");
    m.append("extra");
    ok(keys.next().done && entries.next().done && values.next().done,"stay done");
    ok(orig.next().value[1]===a && orig.next().value[1]===b && orig.next().done,"static");
    ok(m.children.keys===undefined && m.children.entries===undefined,"html surface");
    "###,
    );
}

#[test]
fn node_list_iteration_survives_page_changes_and_checks_receivers() {
    check(
        r###"

    const list=m.childNodes;
    const trap=()=>{throw Error("unexpected lookup")};
    const keys=NodeList.prototype.keys, entries=NodeList.prototype.entries;
    Array.prototype.keys=Array.prototype.entries=Array.prototype.values=trap;
    const it=entries.call(list), k=keys.call(list);
    ok(it[Symbol.iterator]()===it && it.next().value[1]===a && k.next().value===0,"iterator");
    throws("TypeError",()=>entries.call({}));
    throws("TypeError",()=>keys.call(new Proxy(list,{get:trap})));
    const other=new DOMParser().parseFromString("<main></main>","text/html");
    other.adoptNode(m);m.replaceChildren(b,a);
    ok(it.next().value[1]===a,"iterator after adoption");
    "###,
    );
}

#[test]
fn node_list_for_each_skips_removed_positions_and_uses_initial_length() {
    check(
        r###"

    const list=m.childNodes, added=d.createElement("span"), t={};
    const seen=[];
    list.forEach(function(el,i,self){
        ok(this===t && self===list,"receiver");seen.push(el);
        if(!i){a.remove();m.append(added);m.append(a);}
    },t);
    ok(seen.length===2 && seen[0]===a && seen[1]===added,"replacement");
    let hits=0;
    list.forEach(()=>{hits++;m.replaceChildren()});
    ok(hits===1,"shrink");
    "###,
    );
}

#[test]
fn dom_list_indices_are_enumerable_and_follow_live_membership() {
    check(
        r###"

    const live=m.children,nodes=m.childNodes, fixed=m.querySelectorAll("p");
    for(const list of [live,nodes,fixed]){
        const d=Object.getOwnPropertyDescriptor(list,"0");
        ok(d && d.enumerable && d.configurable && !d.writable && d.value===a,"descriptor");
        ok(Object.keys(list).join()==="0,1" && Object.hasOwn(list,0) && !Object.hasOwn(list,2),"keys");
        ok(Object.values(list)[1]===b && Object.entries(list)[0][0]==="0","entries");
        const seen=[];
        for(const key in list)if(Object.hasOwn(list,key))seen.push(key);
        ok(seen.join()==="0,1","for in");
    }
    a.remove();m.prepend("hi");
    ok(Object.keys(live).join()==="0" && Object.keys(nodes).join()==="0,1","live");
    ok(Object.values(fixed)[0]===a && Object.values(live)[0]===b && Object.values(nodes)[1]===b,"identity");
    m.replaceChildren();
    ok(!Object.keys(live).length && !Object.hasOwn(nodes,0) && Object.hasOwn(fixed,0),"empty");
    "###,
    );
}

#[test]
fn indexed_dom_lists_protect_live_slots_and_preserve_expandos() {
    check(
        r###"

    const list=m.childNodes, sym=Symbol("custom");
    ok(!Reflect.set(list,0,"overlap") && !Reflect.set(list,42,"hole"),"set");
    ok(!Reflect.deleteProperty(list,"1") && Reflect.deleteProperty(list,"9"),"delete");
    ok(!Reflect.defineProperty(list,"0",{value:0}) && !Reflect.defineProperty(list,"99",{value:0}),"define");
    ok(!Reflect.preventExtensions(list) && Object.isExtensible(list),"extensible");
    throws("TypeError",()=>Object.freeze(list));
    list.extra=8;list[sym]=7;list["01"]=42;
    Object.defineProperty(list,"private",{value:9});
    const keys=Reflect.ownKeys(list);
    ok(keys.slice(0,-1).join()==="0,1,extra,01,private" && keys.at(-1)===sym,"order");
    ok(list[0]===a && list[1]===b && list[42]===undefined && !(42 in list),"indices");
    ok(!Reflect.deleteProperty(list,"private") && Reflect.deleteProperty(list,"extra"),"ordinary");
    ok(list[sym]===7 && Object.keys(list).join()==="0,1,01","enumerate");
    "###,
    );
}

#[test]
fn dom_list_reflection_uses_initial_methods_and_null_prototype_descriptors() {
    check(
        r###"

    const list=m.childNodes;
    const desc=Object.getOwnPropertyDescriptor, define=Reflect.defineProperty, remove=Reflect.deleteProperty;
    const attack=()=>{throw Error("unexpected lookup")};
    const ro=Reflect.ownKeys, make=Object.defineProperty;
    const obj=Object.prototype;
    const names=["get","set","enumerable","configurable","value","writable"];
    Reflect.getOwnPropertyDescriptor=Reflect.defineProperty=Reflect.deleteProperty=Reflect.ownKeys=Reflect.set=attack;
    for(const name of names)make(obj,name,{__proto__:null,get:attack,configurable:true});
    try{
        ok(define(list,"extra",{__proto__:null,value:5,configurable:true}),"expando");
        ok(desc(list,"extra").value===5 && desc(list,0).value===a,"read");
        ok(ro(list).join()==="0,1,extra" && Object.keys(list).join()==="0,1","own");
        ok(remove(list,"extra"),"remove");
    }finally{for(const name of names)delete obj[name]}
    "###,
    );
}

#[test]
fn form_and_option_collection_indices_have_distinct_write_rules() {
    check(
        r###"

    m.innerHTML='<form><select name=pet><option>a</option><option>b</option></select><input name=x></form>';
    const f=m.firstChild, controls=f.elements, s=controls.pet, options=s.options;
    for(const list of [controls,options]){
        ok(Object.keys(list).join()==="0,1" && Object.values(list)[1]===list[1],"indexed");
        const desc=Object.getOwnPropertyDescriptor(list,"0");
        ok(desc.value===list[0] && desc.writable===(list===options) && desc.enumerable && desc.configurable,"flags");
        ok(!Reflect.deleteProperty(list,1) && Reflect.deleteProperty(list,5),"delete");
        ok(!Reflect.preventExtensions(list) && Object.isExtensible(list),"extensible");
        list.extra=8;ok(Object.keys(list).join()==="0,1,extra" && list.extra===8,"expando");
    }
    ok(!Reflect.set(controls,3,s) && !Reflect.defineProperty(controls,"0",{value:s}),"readonly");
    const fresh=new Option("new");
    ok(Reflect.defineProperty(options,1,{value:fresh}) && s.options[1]===fresh,"define");
    const original=options[0];
    ok(!Reflect.defineProperty(options,0,{value:fresh,configurable:false}) && options[0]===original,"atomic");
    ok(!Reflect.defineProperty(options,0,{get(){throw Error("getter")}}),"getter");
    throws("TypeError",()=>Reflect.defineProperty(options,2,{value:a}));
    ok(options.length===2 && options[0]===original && options[1]===fresh,"invalid");
    controls[1].remove();options[1]=null;
    ok(Object.keys(controls).join()==="0,extra" && Object.keys(options).join()==="0,extra","shrink");
    "###,
    );
}

#[test]
fn specialized_lists_keep_public_receivers_and_ignore_inherited_descriptors() {
    check(
        r###"

    m.innerHTML='<form><select><option>first</option></select></form>';
    const f=m.firstChild, originalKeys=Reflect.ownKeys, def=Reflect.defineProperty, describe=Object.getOwnPropertyDescriptor;
    const trap=()=>{throw Error("page call")};
    const obj=Object.prototype, names=["get","set","enumerable","configurable","value","writable"];
    Reflect.ownKeys=Reflect.getOwnPropertyDescriptor=Object.getOwnPropertyDescriptor=Reflect.defineProperty=Reflect.deleteProperty=Array.prototype.push=trap;
    const sym=Symbol("custom"),own=Symbol("own");let receiver;
    Object.defineProperty(HTMLCollection.prototype,sym,{__proto__:null,set(v){receiver=this}});
    for(const name of names)Object.defineProperty(obj,name,{__proto__:null,get:trap,configurable:true});
    try{
        const controls=f.elements, options=controls[0].options;
        for(const list of [controls,options]){
            list[sym]=7;ok(receiver===list,"receiver");
            ok(def(list,own,{__proto__:null,value:9}),"define");
            ok(originalKeys(list)[1]===own && describe(list,0).value===list[0] && describe(list,own).value===9,"own");
            ok(Object.keys(list).join()==="0","keys");
        }
    }finally{for(const name of names)delete obj[name]}
    "###,
    );
}

#[test]
fn collection_names_are_live_and_do_not_shadow_members() {
    check(
        r###"

    a.className=b.className="x";
    a.setAttribute("name","second");b.id="second";
    const byClass=m.getElementsByClassName("x"), all=m.children;
    for(const l of [all,byClass]){
        ok(l.a===a && l.second===a && l.namedItem("second")===a,"tree order");
        ok("a" in l && "second" in l && !("none" in l),"membership");
    }
    a.setAttribute("name","item");a.id="length";
    for(const l of [all,byClass]){
        ok(l.second===b && l.length===2 && typeof l.item==="function","prototype wins");
        ok(l.namedItem("length")===a && l.namedItem("item")===a && !("a" in l),"namedItem");
    }
    b.className="removed";
    ok(all.second===b && byClass.second===undefined,"refilter");
    b.id="0";
    ok(all[0]===a && all.namedItem("0")===b,"index priority");
    b.id="__proto__";ok(all.__proto__===HTMLCollection.prototype && all.namedItem("__proto__")===b,"proto");
    b.id="constructor";ok(all.constructor===HTMLCollection && all.namedItem("constructor")===b,"constructor");
    "###,
    );
}

#[test]
fn html_named_access_skips_empty_and_foreign_names_and_all_node_lists() {
    check(
        r###"

    m.innerHTML='<svg name="shape" id="drawing"></svg><i name=""></i><form><input type=radio name=g id=r><input type=radio name=g></form>';
    const all=m.children,f=m.lastChild, radios=f.elements.g;
    ok(all.drawing===m.firstChild && !("shape" in all) && all.namedItem("shape")===null,"foreign name");
    ok(all[""]===undefined && all.namedItem("")===null,"empty");
    for(const l of [m.childNodes,radios,d.getElementsByName("g"),m.querySelectorAll("input")]){
        ok(l.r===undefined && !("r" in l) && !("g" in l) && l.drawing===undefined,"NodeList");
    }
    ok(radios.length===2 && f.elements.r===radios[0],"controls");
    "###,
    );
}

#[test]
fn dom_collection_methods_validate_the_interface_before_arguments() {
    check(
        r###"

    const html=m.children, nodes=m.childNodes, fixed=m.querySelectorAll("p");
    const H=HTMLCollection.prototype, L=NodeList.prototype;
    let conversions=0;
    const convert={toString(){conversions++;return "a"},valueOf(){conversions++;return 0}};
    for(const other of [nodes,fixed]){
        throws("TypeError",()=>H.item.call(other,convert));
        throws("TypeError",()=>H.namedItem.call(other,convert));
        throws("TypeError",()=>Object.getOwnPropertyDescriptor(H,"length").get.call(other));
    }
    throws("TypeError",()=>L.item.call(html,convert));
    throws("TypeError",()=>H.item.call({},convert));
    throws("TypeError",()=>H.namedItem.call({},""));
    ok(conversions===0,"receiver first");
    const empty=m.getElementsByClassName("");
    ok(empty.length===0 && empty.item(0)===null && empty.namedItem("a")===null,"empty html collection");
    Object.setPrototypeOf(html,L);
    ok(H.item.call(html,0)===a,"brand independent of prototype");
    throws("TypeError",()=>L.item.call(html,0));
    "###,
    );
}

#[test]
fn html_collection_names_are_non_enumerable_own_properties() {
    check(
        r###"

    a.setAttribute("name","also");b.setAttribute("name","also");
    const list=m.children, sym=Symbol("s");
    list.extra=8;list[sym]=3;
    const keys=Reflect.ownKeys(list);
    ok(keys.slice(0,-1).join()==="0,1,a,also,b,extra" && keys.at(-1)===sym,"order");
    ok(Object.keys(list).join()==="0,1,extra","non-enumerable");
    const desc=Object.getOwnPropertyDescriptor(list,"also");
    ok(desc && desc.value===a && !desc.enumerable && !desc.writable && desc.configurable,"named descriptor");
    ok(!Reflect.set(list,"also",10) && !Reflect.deleteProperty(list,"a"),"immutable");
    ok(!Reflect.defineProperty(list,"b",{value:0}) && list.b===b,"define");
    a.remove();ok(Object.getOwnPropertyDescriptor(list,"also").value===b && !Object.hasOwn(list,"a"),"first removed");
    b.id="extra";ok(list.extra===8 && list.namedItem("extra")===b,"expando wins");
    delete list.extra;ok(list.extra===b && !Object.keys(list).includes("extra"),"visible again");
    "###,
    );
}

#[test]
fn html_collection_named_keys_follow_filter_edits_and_prototype_shadowing() {
    check(
        r###"

    const l=m.getElementsByTagName("*"), proto=HTMLCollection.prototype;
    a.setAttribute("name","item");b.id="length";
    ok(Object.getOwnPropertyNames(l).join()==="0,1,a","initial");
    a.id="constructor";b.id="02";b.setAttribute("name","__proto__");
    ok(Object.getOwnPropertyNames(l).join()==="0,1,02","ignore builtins");
    Object.defineProperty(proto,"02",{configurable:true,get(){return this}});
    ok(!Object.hasOwn(l,"02") && l["02"]===l && l.namedItem("02")===b,"shadowed");
    delete proto["02"];ok(Object.hasOwn(l,"02") && l["02"]===b,"unshadowed");
    const d2=new DOMParser().parseFromString("<main></main>","text/html");
    d2.adoptNode(m);a.id="new";b.id="0";
    ok(!Object.hasOwn(l,"02") && l.new===a && l.namedItem("0")===b,"adopted");
    ok(Object.getOwnPropertyNames(l).join()==="0,1,new" && l[0]===a,"numeric name");
    "###,
    );
}

#[test]
fn named_descriptors_on_specialized_lists_return_public_controls() {
    check(
        r###"

    m.innerHTML='<form><select name=pet><option id=dog>dog</option></select><input name=g id=r type=radio><input name=g type=radio></form>';
    const f=m.firstChild, c=f.elements, s=c.pet, options=s.options;
    const desc=Object.getOwnPropertyDescriptor(c,"g");
    ok(desc && desc.value instanceof RadioNodeList && desc.value.length===2 && !desc.enumerable,"group");
    ok(Object.getOwnPropertyNames(c).join()==="0,1,2,pet,r,g" && Object.keys(c).join()==="0,1,2","names");
    ok(Object.getOwnPropertyDescriptor(options,"dog").value===s[0],"option");
    ok(!Reflect.set(c,"g",7) && !Reflect.deleteProperty(options,"dog"),"writes");
    c[2].remove();ok(Object.getOwnPropertyDescriptor(c,"g").value===c[1],"single control");
    ok(!Object.getOwnPropertyNames(desc.value).includes("r"),"radio only indices");
    "###,
    );
}

#[test]
fn enumeration_stays_consistent_during_public_prototype_lookups() {
    check(
        r###"

    const l=m.children, old=Object.getPrototypeOf(l);
    let once=true;
    Object.setPrototypeOf(l,new Proxy(old,{has(t,k){
        if(k==="b" && once){
            once=false;
            a.id="new";
            Object.defineProperty(l,"a",{value:5,enumerable:true,configurable:true});
        }
        return Reflect.has(t,k);
    }}));
    const own=Reflect.ownKeys(l);
    ok(!once && own.join()==="0,1,b,a" && l.a===5,"unique");
    ok(l.new===a && Object.hasOwn(l,"new") && !Object.keys(l).includes("new"),"invalidation");
    Object.setPrototypeOf(l,old);
    ok(Object.getOwnPropertyNames(l).join()==="0,1,new,b,a","tree order");
    "###,
    );
}

#[test]
fn named_option_descriptors_follow_selection_and_attribute_changes() {
    check(
        r###"

    m.innerHTML='<select><option id=first selected>First</option><option id=last>Last</option></select>';
    const sel=m.firstChild, active=sel.selectedOptions, all=sel.options;
    ok(Object.getOwnPropertyNames(active).join()==="0,first","before");
    sel.selectedIndex=1;
    ok(!Object.hasOwn(active,"first") && Object.hasOwn(active,"last") && active.last===all[1],"selection");
    ok(Object.getOwnPropertyNames(all).join()==="0,1,first,last","options");
    all[1].id="updated";ok(!("last" in all) && Object.hasOwn(all,"updated") && all.updated===active[0],"rename");
    ok(Object.getOwnPropertyNames(active).join()==="0,updated","after");
    "###,
    );
}

#[test]
fn form_membership_is_in_document_order_and_invalidated_by_attribute_edits() {
    check(
        r###"

    m.innerHTML='<input name=z form=f><form id=f><input id=x name=x><input name=g><input name=g></form><form id=h></form>';
    const f=m.children[1], other=m.lastChild, all=f.elements, outside=m.firstChild, one=all[1], group=all.g;
    ok(all.length===4 && all.x===one && all.z===outside && group.length===2,"initial");
    ok(Object.getOwnPropertyDescriptor(all,"x").value===one,"duplicate id and name");
    outside.setAttribute("form","h");
    ok(other.elements[0]===outside && all.length===3 && all[0]===one && all.z===undefined,"owner");
    one.id="renamed";one.name="g";
    ok(all.x===undefined && all.renamed===one && group[0]===one && group.length===3,"rename");
    f.append(one);
    ok(group[2]===one && all.g[2]===one && group.length===3,"reorder");
    f.remove();
    ok(all.renamed===one && group[2]===one,"detached");
    const doc=new DOMParser().parseFromString("<main></main>","text/html");
    doc.adoptNode(f);one.remove();
    ok(group.length===2 && !all.renamed && all[0]===group[0],"adoption");
    "###,
    );
}

#[test]
fn cached_membership_does_not_cache_radio_state_or_omit_new_custom_controls() {
    check(
        r###"

    m.innerHTML='<form><input type=radio name=g value=a checked><x-tool name=z></x-tool><input type=radio name=g value=b></form>';
    const f=m.firstChild,l=f.elements, r=l.g, node=f.children[1];
    ok(l.length===2 && r.value==="a" && !l.z,"before association");
    class Tool extends HTMLElement {
        static formAssociated=true;
        constructor(){super();this.internals=this.attachInternals();}
    }
    customElements.define("x-tool",Tool);
    ok(l.length===3 && l.z===node && l[1]===node,"after association");
    r[1].checked=true;
    ok(r.value==="b" && l.g[1]===r[1],"user state");
    f.reset();
    ok(r.value==="a","reset");
    "###,
    );
}

#[test]
fn html_collection_iteration_follows_changes_between_steps() {
    check(
        r###"

    a.className=b.className="x";
    const lists=[m.children,m.getElementsByTagName("p"),m.getElementsByClassName("x")];
    const iterators=lists.map(l=>l[Symbol.iterator]());
    for(const it of iterators)ok(it.next().value===a,"first");
    a.remove();const c=d.createElement("p");c.className="x";m.append(c);
    for(const it of iterators)ok(it.next().value===c,"replacement");
    m.append(a);
    for(const it of iterators)ok(it.next().value===a && it.next().done,"growth");
    m.append(d.createElement("p"));
    for(const it of iterators)ok(it.next().done,"exhausted");
    "###,
    );
}

#[test]
fn table_and_form_collection_iterators_track_current_membership() {
    check(
        r###"

    m.innerHTML='<table><tbody><tr></tr><tr></tr></tbody></table><form><select multiple><option selected>A</option><option selected>B</option><option>C</option></select><input name=x></form>';
    const table=m.firstChild, form=m.lastChild, select=form.firstChild;
    const rows=table.rows, f=form.elements, o=select.options, s=select.selectedOptions;
    const r=rows[Symbol.iterator](), fields=f[Symbol.iterator](), opts=o[Symbol.iterator](), picked=s[Symbol.iterator]();
    ok(r.next().value===rows[0] && fields.next().value===select &&
       opts.next().value===o[0] && picked.next().value===o[0],"start");
    const tr=table.insertRow(1);const field=d.createElement("input");form.insertBefore(field,form.lastChild);
    o[1].selected=false;o[2].selected=true;
    ok(picked.next().value===o[2] && picked.next().done,"selected");
    const fresh=new Option("new");o[1]=fresh;
    ok(r.next().value===tr && fields.next().value===field && opts.next().value===fresh,"next");
    table.deleteRow(2);form.lastChild.remove();select.remove(2);
    ok(r.next().done && fields.next().done && opts.next().done,"shrink");
    "###,
    );
}

#[test]
fn specialized_lists_distinguish_root_kind_and_document() {
    check(
        r###"

    m.innerHTML='<table><tbody><tr><td></td></tr></tbody><tbody><tr></tr></tbody></table><label for=x>one</label><input id=x>';
    const t=m.firstChild, bodies=t.tBodies, rows=t.rows, input=m.lastChild, labels=input.labels;
    ok(rows.length===2 && rows[0]===bodies[0].firstChild && bodies[1]===rows[1].parentNode,"kinds");
    ok(labels.length===1 && labels[0]===t.nextSibling,"label");
    const d2=new DOMParser().parseFromString("<main></main>","text/html");
    const iter=rows[Symbol.iterator]();ok(iter.next().value===rows[0],"first");
    d2.adoptNode(m);t.deleteRow(1);
    const added=t.insertRow();ok(iter.next().value===added && rows[1]===added,"adopt");
    input.id="z";ok(labels.length===0 && labels[0]===undefined,"attributes");
    ok(added.parentNode===bodies[0],"parent of the last row");
    bodies[0].remove();
    ok(rows.length===0 && bodies.length===1 && !rows.item(0),"both rows removed");
    const replacement=bodies[0].insertRow();
    ok(rows.length===1 && rows[0]===replacement && bodies[0].rows[0]===replacement,"repopulate");
    "###,
    );
}

#[test]
fn attribute_methods_use_the_current_document_after_string_conversion() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<main></main>","text/html");
    let calls=0;
    function move(to,name,then){
        return {toString(){++calls;to.adoptNode(m);if(then)then();return name}};
    }
    const seen=new MutationObserver(()=>{});
    seen.observe(a,{attributes:true,attributeOldValue:true});
    a.setAttribute(move(other,"title"),"other");
    ok(a.title==="other" && a.ownerDocument===other && calls===1,"write name");
    a.setAttribute("title",move(d,"back"));
    ok(a.title==="back" && calls===2,"write value");
    ok(a.getAttribute(move(other,"title",()=>{a.title="changed"}))==="changed","read");
    ok(!a.hasAttribute(move(d,"title",()=>a.removeAttribute("title"))),"membership");
    ok(a.toggleAttribute(move(other,"required")) && a.hasAttribute("required"),"toggle");
    a.removeAttribute(move(d,"required"));
    ok(!a.hasAttribute("required") && calls===6,"remove");
    const records=seen.takeRecords();
    ok(records.length===6 && records.every(r=>r.target===a) && records[1].oldValue==="other","records");
    "###,
    );
}

#[test]
fn element_and_fragment_queries_resolve_after_argument_conversion() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<main></main>","text/html");
    a.className="match";
    let count=0;
    function move(root,to,what,edit){
        return {toString(){++count;to.adoptNode(root);if(edit)edit();return what}};
    }
    ok(m.querySelector(move(m,other,"#a"))===a,"one");
    const fixed=m.querySelectorAll(move(m,d,".match",()=>b.className="match"));
    ok(fixed[0]===a && fixed[1]===b,"all");
    const tags=m.getElementsByTagName(move(m,other,"p"));
    const classes=m.getElementsByClassName(move(m,d,"match"));
    ok(tags[0]===a && classes[1]===b,"live queries");
    ok(a.matches(move(m,other,".new",()=>a.className="new")),"matches");
    ok(a.closest(move(m,d,"main"))===m,"closest");
    const frag=d.createDocumentFragment();frag.append(m);
    ok(frag.getElementById(move(frag,other,"b"))===b && count===7,"fragment");
    b.remove();ok(tags.length===1 && classes.length===0 && fixed[1]===b,"membership");
    "###,
    );
}

#[test]
fn reentrant_attribute_validation_preserves_the_updated_target_on_failure() {
    check(
        r###"

    const other=new DOMParser().parseFromString("<main></main>","text/html");
    let seen="";
    const name={toString(){seen+="n";other.adoptNode(m);return "data-test"}};
    const value={toString(){seen+="v";a.setAttribute("data-test","nested");throw Error("stop")}};
    throws("Error",()=>a.setAttribute(name,value));
    ok(seen==="nv" && a.dataset.test==="nested","nested effect only");
    throws("TypeError",()=>Element.prototype.setAttribute.call({},name,value));
    ok(seen==="nv","brand first");
    const invalid={toString(){d.adoptNode(m);return "bad name"}};
    throws("InvalidCharacterError",()=>a.setAttribute(invalid,"ignored"));
    ok(a.ownerDocument===d && a.dataset.test==="nested","failed validation");
    "###,
    );
}

#[test]
fn attribute_lookups_share_wrappers_and_use_real_prefixes() {
    check(
        r###"
        const attrs=a.attributes,id=attrs[0];
        ok(a.getAttributeNode("ID")===id && attrs.getNamedItemNS(null,"id")===id,"HTML id");
        ok(a.getAttributeNodeNS("","id")===id&&a.hasAttributeNS(null,"id"),"empty");
        ok(!a.hasAttributeNS("","ID")&&a.getAttributeNodeNS(null,"ID")===null,"case");
        ok(a.getAttributeNode("missing")===null&&attrs.getNamedItemNS(null,"absent")===null,"missing");
        a.setAttribute("xml:lang","sv");
        const plain=a.getAttributeNode("XML:lang");
        ok(plain.localName==="xml:lang"&&plain.prefix===null&&plain.namespaceURI===null,"literal colon");
        ok(a.getAttributeNodeNS(null,"xml:lang")===plain&&attrs.getNamedItemNS(null,"lang")===null,"plain");
        a.setAttribute("__proto__","safe");
        ok(a.getAttributeNode("__proto__")===attrs.item(2)&&attrs[2].value==="safe","key");
        a.id="updated";
        ok(id.nodeValue==="updated"&&id.ownerElement===a,"live");
        a.removeAttribute("id");
        ok(id.ownerElement===null&&a.getAttributeNode("id")===null,"removed");
    "###,
    );
}

#[test]
fn attribute_nodes_share_namespace_resolution_with_xml_and_xpath() {
    check(
        r###"
        const x=new DOMParser().parseFromString('<r xmlns:p="urn:one"><e p:k="a" k="b" xml:lang="sv"/></r>',"application/xml");
        const r=x.documentElement, el=r.firstChild, attrs=el.attributes;
        const key=el.getAttributeNodeNS("urn:one","k");
        ok(key instanceof Attr && key===attrs[0] && key===el.getAttributeNode("p:k"),"qualified");
        ok(key.prefix==="p"&&key.localName==="k"&&key.namespaceURI==="urn:one","metadata");
        ok(key===x.evaluate("//e/@p:k",x,()=>"urn:one",9).singleNodeValue,"XPath");
        ok(el.getAttributeNode("P:k")===null&&attrs.getNamedItem("p:K")===null,"case");
        ok(attrs.getNamedItemNS(null,"k")===attrs[1]&&attrs.getNamedItemNS("urn:one","k")===key,"unqualified");
        ok(attrs.getNamedItemNS("urn:two","k")===null&&!el.hasAttributeNS("urn:one","K"),"mismatch");
        ok(el.hasAttributeNS("http://www.w3.org/XML/1998/namespace","lang"),"xml");
        const ns=r.getAttributeNodeNS("http://www.w3.org/2000/xmlns/","p");
        ok(ns.prefix==="xmlns"&&ns.value==="urn:one","declaration");
    "###,
    );
}

#[test]
fn attribute_lookup_converts_arguments_before_resolving_positions() {
    check(
        r###"
        const attrs=a.attributes;
        a.title="second";
        ok(attrs.item({valueOf(){a.removeAttribute("id");return 0}})===attrs.title,"coerce");
        const it=attrs[Symbol.iterator]();
        ok(it.next().value===attrs.title,"first");
        a.lang="sv";
        ok(it.next().value===attrs.lang&&it.next().done,"added");
        ok(attrs.item(-1)===null&&attrs.item(4294967296)===attrs.title,"index");
        const other=d.implementation.createHTMLDocument();
        let log="";
        const ns={toString(){log+="a";return ""}};
        const local={toString(){log+="b";other.adoptNode(m);return "lang"}};
        ok(a.getAttributeNodeNS(ns,local)===attrs[1]&&attrs[1].ownerDocument===other&&log==="ab","converted");
        for(const fn of [()=>attrs.item(),()=>attrs.getNamedItem(),()=>attrs.getNamedItem(Symbol()),
            ()=>attrs.getNamedItemNS(ns),()=>a.getAttributeNode(),()=>a.getAttributeNodeNS(ns),()=>a.hasAttributeNS(ns),
            ()=>a.getAttributeNode.call({},ns),()=>attrs.getNamedItemNS.call({},ns,local),
            ()=>attrs[Symbol.iterator].call({}),()=>a.getAttributeNode(Symbol()),()=>a.getAttributeNodeNS(Symbol(),"k")])
            throws("TypeError",fn);
        ok(log==="ab","validate before conversion");
    "###,
    );
}

#[test]
fn attribute_lookups_keep_captured_methods_when_page_replaces_descriptors() {
    check(
        r###"
        const E=Element.prototype;
        const query=E.getAttributeNode,queryNS=E.getAttributeNodeNS,has=E.hasAttributeNS;
        const trap=()=>{throw Error("page hook")};
        E.getAttributeNode=E.getAttributeNodeNS=E.getAttribute=E.getAttributeNames=E.getAttributeNS=trap;
        Object.defineProperty(E,"attributes",{get:trap});
        const entry=query.call(a,"id");
        ok(entry.value==="a" && queryNS.call(a,null,"id")===entry&&has.call(a,null,"id"),"captured");
        ok(E.getAttributeNode===trap&&Object.getOwnPropertyDescriptor(E,"attributes").get===trap,"replaced");
    "###,
    );
}

#[test]
fn namespace_collections_match_local_names_case_and_wildcards() {
    check(
        r###"
        const xml=new DOMParser().parseFromString('<r xmlns:p="urn:one" xmlns:q="urn:two"><p:Item id="a"/><p:item/><q:Item/><Item/></r>',"application/xml");
        const r=xml.documentElement;
        const upper=xml.getElementsByTagNameNS("*","Item"),one=r.getElementsByTagNameNS("urn:one","*");
        ok(upper instanceof HTMLCollection&&one.length===2&&upper.length===3,"length");
        ok(upper[0]===one.item(0)&&upper.namedItem("a")===one[0],"identity");
        ok(one[1]===r.children[1]&&upper[1]===r.children[2],"case");
        ok(r.getElementsByTagNameNS(null,"Item")[0]===r.lastChild&&r.getElementsByTagNameNS("","*").length===1,"unqualified");
        ok(xml.getElementsByTagNameNS(undefined,"r")[0]===r,"undefined");
        ok(!xml.getElementsByTagNameNS("urn:one","p:Item").length,"only local");
        ok(xml.getElementsByTagNameNS("*","*").length===5&&r.getElementsByTagNameNS("*","*").length===4,"root");
        ok(r.getElementsByTagNameNS("urn:absent","*").length===0,"missing");
        const extra=xml.createElementNS("urn:one","alt:Item");
        r.prepend(extra);
        ok(one.length===3&&one[0]===extra&&upper[0]===extra,"live");
        extra.remove();
        ok(one.length===2&&one[0]===upper[0],"remove");
    "###,
    );
}

#[test]
fn namespace_collections_use_native_resolution_and_live_tree_order() {
    check(
        r###"
        const html="http://www.w3.org/1999/xhtml",svg="http://www.w3.org/2000/svg";
        const ps=m.getElementsByTagNameNS(html,"p"),drawings=d.getElementsByTagNameNS(svg,"*");
        ok(ps.length===2&&!d.getElementsByTagNameNS(html,"P").length,"HTML case");
        const shape=d.createElementNS(svg,"linearGradient"),t=d.createElement("template");
        t.content.append(d.createElementNS(svg,"circle"));
        m.append(shape,t);
        ok(drawings.length===1&&drawings[0]===shape,"template");
        ok(m.getElementsByTagNameNS(svg,"linearGradient")[0]===shape&&!m.getElementsByTagNameNS(svg,"lineargradient").length,"SVG case");
        for(const target of [shape,a,b,m]){
            Object.defineProperty(target,"namespaceURI",{get(){throw Error("namespace trap")}});
            Object.defineProperty(target,"localName",{get(){throw Error("name trap")}});
        }
        const list=m.getElementsByTagNameNS(svg,"*"),other=d.implementation.createHTMLDocument();
        const it=list[Symbol.iterator]();
        ok(it.next().value===shape,"first");
        other.adoptNode(m);
        const circle=other.createElementNS(svg,"circle");
        m.append(circle);
        ok(drawings.length===0&&list.length===2&&list[1]===circle&&it.next().value===circle,"move");
        ok(ps.length===2&&ps[1]===b,"HTML move");
    "###,
    );
}

#[test]
fn namespace_queries_validate_the_interface_before_converting_arguments() {
    check(
        r###"
        let order="";
        const other=d.implementation.createHTMLDocument();
        const ns={toString(){order+="1";return "*"}};
        const name={toString(){order+="2";other.adoptNode(m);return "p"}};
        for(const fn of [()=>d.getElementsByTagNameNS.call(a,ns,name),()=>a.getElementsByTagNameNS.call(d,ns,name),
            ()=>m.getElementsByTagNameNS.call(d.createDocumentFragment(),ns,name),
            ()=>m.getElementsByTagNameNS(ns),()=>d.getElementsByTagNameNS(),()=>d.getElementsByTagNameNS(Symbol(),name)])
            throws("TypeError",fn);
        ok(order==="","validate first");
        const list=m.getElementsByTagNameNS(ns,name);
        ok(order==="12"&&list.length===2&&list[1]===b&&b.ownerDocument===other,"reentrant");
        throws("TypeError",()=>d.getElementsByTagNameNS(null,Symbol()));
    "###,
    );
}

#[test]
fn detached_attributes_keep_last_value_across_reinsertion() {
    check(
        r###"
        const attrs=a.attributes,id=attrs.id;
        a.id="last";
        a.removeAttribute("id");
        a.id="current";
        const fresh=attrs.id;
        ok(id!==fresh && fresh===a.getAttributeNode("ID") && id.ownerElement===null,"identity");
        ok(id.value==="last"&&id.nodeValue==="last"&&id.textContent==="last","value before removal");
        ok(fresh.value==="current"&&fresh.ownerElement===a,"live");
        a.lang="sv";a.title="label";
        const lang=attrs.lang,title=attrs.title;
        a.removeAttribute("id");
        a.removeAttribute("lang");
        a.setAttribute("lang","en");
        ok(lang!==attrs.lang&&lang.value==="sv"&&title===attrs.item(0),"indices shifted");
        ok(title.ownerElement===a&&title.value==="label","unrelated");
        a.title="";
        a.toggleAttribute("title",false);
        a.toggleAttribute("title",true);
        ok(title.value===""&&title.ownerElement===null&&attrs.title!==title,"empty");
    "###,
    );
}

#[test]
fn attribute_removal_and_adoption_freeze_the_correct_document() {
    check(
        r###"
        const first=d.implementation.createHTMLDocument(),second=d.implementation.createHTMLDocument();
        const old=a.getAttributeNode("id");
        first.adoptNode(m);
        a.id="from-first";
        a.removeAttribute("id");
        a.id="fresh";
        const live=a.attributes[0];
        second.adoptNode(m);
        ok(old.ownerDocument===first&&old.ownerElement===null&&old.value==="from-first","moved before removal");
        ok(live!==old&&live.ownerDocument===second&&live.ownerElement===a,"still attached");
        const copy=second.importNode(a,true),other=copy.attributes.id;
        copy.id="copy";copy.removeAttribute("id");
        ok(live.value==="fresh"&&other.value==="copy"&&other!==live,"independent");
        a.id="from-second";a.removeAttribute("id");d.adoptNode(m);
        ok(live.ownerDocument===second&&live.value==="from-second"&&live.ownerElement===null,"removed before return");
    "###,
    );
}

#[test]
fn detached_attribute_does_not_rejoin_xpath_or_follow_implicit_removal() {
    check(
        r###"
        const first=d.createElement("details"),second=d.createElement("details");
        first.setAttribute("name","g");second.setAttribute("name","g");
        m.append(first,second);
        first.setAttribute("open","a");
        const before=first.getAttributeNode("open");
        first.setAttribute("open","last");
        second.setAttribute("open","");
        ok(!first.hasAttribute("open")&&before.value==="last","core removal");
        first.setAttribute("open","again");
        ok(first.attributes.open!==before&&before.ownerElement===null,"new");
        const x=d.evaluate("//p/@id",d,null,9).singleNodeValue;
        ok(x===a.attributes.id,"initial XPath");
        a.id="last";a.removeAttribute("id");a.id="new";
        const y=d.evaluate("//p/@id",d,null,9).singleNodeValue;
        ok(y!==x && y===a.attributes.id&&x.value==="last"&&y.value==="new","XPath");
        ok(d.evaluate("count(..)",x,null,1).numberValue===0,"detached XPath parent");
    "###,
    );
}

#[test]
fn attribute_cache_churn_never_reuses_a_retained_entry() {
    check(
        r###"
        const map=a.attributes;
        const old=map[0];
        for(let i=0;i<1100;i++){
            const item=map[0];
            a.id=String(i);
            a.removeAttribute("id");
            a.id="added";
            ok(item!==map[0]&&item.value===String(i)&&item.ownerElement===null,"turn "+i);
        }
        ok(old.value==="0"&&map.length===1&&map.id===map[0],"last");
    "###,
    );
}

#[test]
fn detached_namespaced_attribute_keeps_its_original_namespace() {
    check(
        r###"
        const x=new DOMParser().parseFromString('<r xmlns:p="urn:one"><e p:k="a"/></r>',"application/xml");
        const el=x.documentElement.firstChild, key=el.getAttributeNodeNS("urn:one","k");
        el.removeAttribute("p:k");
        el.setAttribute("p:k","plain");
        const fresh=el.getAttributeNode("p:k");
        ok(key!==fresh&&fresh.prefix===null&&fresh.namespaceURI===null,"current");
        ok(key.ownerElement===null&&key.prefix==="p"&&key.localName==="k"&&key.namespaceURI==="urn:one","removed");
        ok(x.evaluate("namespace-uri(.)",key,null,2).stringValue==="urn:one","XPath URI");
        ok(x.evaluate("count(..)",key,null,1).numberValue===0,"XPath parent");
    "###,
    );
}

#[test]
fn token_iterators_read_the_current_position() {
    check(
        r###"
        a.className="a b c";
        const t=a.classList,v=t.values(),k=t.keys(),e=t.entries();
        ok(v.next().value==="a" && k.next().value===0 && e.next().value.join()==="0,a","first");
        t.remove("a");
        ok(v.next().value==="c"&&e.next().value.join()==="1,c"&&k.next().value===1,"removed");
        t.value="one two three four";
        ok([...v].join()==="three,four"&&[...k].join()==="2,3"&&[...e].map(x=>x.join(":")).join()==="2:three,3:four","new");
        t.add("five");
        ok(v.next().done&&k.next().done&&e.next().done,"finished");
        const seen=[],self={};
        t.forEach(function(value,i,list){
            ok(list===t&&this===self,"callback");
            seen.push(i+":"+value);
            if(i===0)t.value="a b c d e f";
            if(i===2)t.value="a b c d";
        },self);
        ok(seen.join()==="0:one,1:b,2:c,3:d","forEach");
        for(const f of [t.keys,t.values,t.entries,t.forEach])throws("TypeError",()=>f.call({},()=>{}));
    "###,
    );
}

#[test]
fn rel_and_for_token_iterators_track_host_attributes_and_adoption() {
    check(
        r###"
        const link=d.createElement("a"), output=d.createElement("output");
        m.append(link,output);
        const other=d.implementation.createHTMLDocument();
        link.rel="help author";output.setAttribute("for","a b");
        const r=link.relList,o=output.htmlFor;
        const x=r[Symbol.iterator](),y=o.values();
        ok(x.next().value==="help"&&y.next().value==="a","first");
        other.adoptNode(m);
        link.setAttribute("rel","next prev nofollow");output.setAttribute("for","b c a");
        ok([...x].join()==="prev,nofollow"&&[...y].join()==="c,a","moved");
        ok(r.length===3&&o.length===3&&r[0]==="next"&&o[0]==="b","members");
    "###,
    );
}

#[test]
fn reflected_attribute_and_token_conversions_can_move_their_target() {
    check(
        r###"
        const other=d.implementation.createHTMLDocument();
        const move=(doc,value)=>({toString(){doc.adoptNode(m);return value}});
        a.title=move(other,"one");
        ok(a.title==="one"&&a.ownerDocument===other,"title");
        a.className=move(d,"first second");
        ok(a.className==="first second"&&a.ownerDocument===d,"className");
        const list=a.classList;
        list.add(move(other,"third"),"last");
        ok([...list].join()==="first,second,third,last","add");
        list.remove(move(d,"first"));
        ok(list.value==="second third last","remove");
        list.replace(move(other,"last"),"suffix");
        ok(list.contains(move(d,"suffix")),"contains");
        ok(list.toggle(move(other,"second"))===false&&list[0]==="third","toggle");
        ok(list.item({valueOf(){d.adoptNode(m);a.className="a b";return 1}})==="b","index");
        a.tabIndex={valueOf(){other.adoptNode(m);return 3}};
        ok(a.tabIndex===3&&a.getAttribute("tabindex")==="3","tabindex");
    "###,
    );
}

#[test]
fn token_cache_distinguishes_attributes_and_rejects_oversized_sets() {
    check(
        r###"
        const el=d.createElement("a");
        el.className="x y";el.rel="author next";
        const t=el.classList,r=el.relList;
        ok(t[0]==="x"&&r[0]==="author"&&t[0]==="x","attribute key");
        const names=Array.from({length:4096},(_,i)=>"k"+i);
        t.value=names.join(" ");
        ok(t.length===4096&&t.item(4095)==="k4095"&&t.contains("k0"),"limit");
        t.value+=" excess";
        for(const f of [()=>t.length,()=>t[0],()=>t.contains("k0"),()=>t.values().next()])
            throws("RangeError",f);
        t.value="valid";
        ok(t.length===1&&t[0]==="valid"&&!t.contains("excess"),"recovered");
    "###,
    );
}

#[test]
fn attribute_nodes_have_no_children_or_dom_parent() {
    check(
        r###"
        const id=a.attributes.id;
        ok(d.hasChildNodes()&&m.hasChildNodes()&&a.hasChildNodes()&&!a.firstChild.hasChildNodes(),"children");
        const t=d.createElement("template");
        t.innerHTML="<b></b>";
        ok(!t.hasChildNodes()&&t.content.hasChildNodes(),"template content");
        ok(a.hasAttributes()&&!m.hasAttributes(),"attribute count");
        ok(!id.isConnected&&id.getRootNode()===id&&id.getRootNode({composed:true})===id,"root");
        ok(id.parentNode===null&&id.parentElement===null&&id.nextSibling===null&&id.previousSibling===null,"parent");
        ok(id.firstChild===null&&id.lastChild===null&&!id.hasChildNodes(),"empty");
        const list=id.childNodes;
        ok(list instanceof NodeList&&list===id.childNodes&&!list.length&&list.item(0)===null,"list");
        ok(id.contains(id)&&!a.contains(id)&&!id.contains(a)&&!id.contains(null),"contains");
        ok(!d.contains(id)&&id.isEqualNode(id)&&!id.isEqualNode(a)&&!a.isEqualNode(id),"attribute");
        for(const fn of [()=>id.contains(),()=>id.contains({}),()=>id.getRootNode(1),()=>id.isEqualNode({}),
            ()=>id.compareDocumentPosition(null),()=>a.hasAttributes.call(id),()=>a.hasChildNodes.call({})])
            throws("TypeError",fn);
        a.removeAttribute("id");
        ok(!a.hasAttributes()&&id.getRootNode()===id&&id.contains(id)&&!id.hasChildNodes(),"detached");
    "###,
    );
}

#[test]
fn attribute_order_uses_owner_and_attribute_list_without_treating_it_as_a_child() {
    check(
        r###"
        a.setAttribute("data-next","v");
        const id=a.attributes.id,last=a.attributes[1],c=a.firstChild;
        function pair(x,y,xy,yx){
            ok(x.compareDocumentPosition(y)===xy&&y.compareDocumentPosition(x)===yx,"pair "+xy+","+yx);
        }
        pair(id,id,0,0);pair(a,id,20,10);pair(m,id,20,10);pair(id,last,36,34);pair(id,c,4,2);
        pair(id,b,4,2);pair(id,b.attributes.id,4,2);
        function separate(x,y){
            const f=x.compareDocumentPosition(y),r=y.compareDocumentPosition(x);
            ok((f===35||f===37)&&(f^r)===6&&x.compareDocumentPosition(y)===f,"disconnected");
        }
        const other=d.implementation.createHTMLDocument();
        other.adoptNode(a);
        separate(id,b);pair(id,last,36,34);pair(a,id,20,10);
        a.removeAttribute("id");
        separate(id,a);separate(id,last);pair(id,id,0,0);
        a.removeAttribute("data-next");
        separate(id,last);pair(last,last,0,0);
        a.setAttribute("id","a");
        ok(id.isEqualNode(a.attributes.id)&&!id.isSameNode(a.attributes.id),"same value");
        separate(id,a.attributes.id);
    "###,
    );
}

#[test]
fn attribute_equality_reads_native_namespaces_local_names_and_values() {
    check(
        r###"
        function parse(p,ns,value){
            const x=new DOMParser().parseFromString('<e xmlns:'+p+'="'+ns+'" '+p+':k="'+value+'"/>',"application/xml");
            return x.documentElement.getAttributeNodeNS(ns,"k");
        }
        const x=parse("p","urn:key","A"),y=parse("q","urn:key","A"),z=parse("q","urn:other","A"),v=parse("p","urn:key","a");
        const trap=()=>{throw Error("descriptor")};
        for(const key of ["ownerElement","name","localName","value","namespaceURI","nodeValue","prefix"]){
            Object.defineProperty(x,key,{get:trap});Object.defineProperty(y,key,{get:trap});
        }
        ok(x.isEqualNode(y)&&y.isEqualNode(x)&&!x.isEqualNode(z)&&!x.isEqualNode(v),"equality");
        ok((x.compareDocumentPosition(y)&33)===33&&!x.contains(y),"comparison");
        let n=0;
        ok(x.getRootNode({get composed(){n++;return true}})===x&&n===1,"dictionary");
        const name=a.attributes.id,copy=a.cloneNode().attributes.id;
        ok(copy.isEqualNode(name),"initial");
        a.id="new";ok(!copy.isEqualNode(name),"current");
        a.removeAttribute("id");a.id="a";
        ok(!copy.isEqualNode(name)&&copy.isEqualNode(a.attributes.id),"frozen");
    "###,
    );
}

#[test]
fn node_getters_accept_attributes_and_attr_getters_enforce_their_brand() {
    check(
        r###"
        const id=a.attributes.id, own=Object.getOwnPropertyDescriptor;
        for(const [key,value] of [["nodeName","id"],["nodeType",2],["nodeValue","a"],["textContent","a"],
            ["firstChild",null],["nextSibling",null],["parentElement",null],["ownerDocument",d],["isConnected",false]]){
            ok(own(Node.prototype,key).get.call(id)===value,key);
        }
        for(const key of ["name","namespaceURI","ownerElement","specified","parentNode","parentElement","nodeType"]){
            const get=own(Attr.prototype,key).get;
            throws("TypeError",()=>get.call(a));
            throws("TypeError",()=>get.call(Object.create(Attr.prototype)));
        }
        a.id="new";a.removeAttribute("id");
        ok(own(Node.prototype,"nodeValue").get.call(id)==="new","detached value");
    "###,
    );
}

#[test]
fn named_node_map_named_properties_are_live_and_legacy_unenumerable() {
    check(
        r###"
        const attrs=a.attributes,desc=k=>Object.getOwnPropertyDescriptor(attrs,k);
        a.title="a";a.setAttribute("data-local","x");
        ok(Reflect.ownKeys(attrs).join()==="0,1,2,id,title,data-local","own keys");
        ok(Object.keys(attrs).join()==="0,1,2","enumeration");
        const title=desc("title");
        ok(title.value===attrs.item(1)&&!title.enumerable&&!title.writable&&title.configurable,"named");
        ok(desc("1").value===attrs.title&&desc("1").enumerable,"index");
        ok(!("TITLE" in attrs)&&attrs.TITLE===undefined&&desc("TITLE")===undefined,"exact property");
        ok(attrs.getNamedItem("TITLE")===attrs.title,"folded HTML method");
        ok(!Reflect.set(attrs,"title","bad")&&!Reflect.deleteProperty(attrs,"title"),"read only");
        a.removeAttribute("title");
        ok(!Object.hasOwn(attrs,"title")&&attrs.title===undefined&&title.value.ownerElement===null,"removed");
        a.title="b";
        ok(attrs.title!==title.value&&desc("title").value.value==="b","new");
        ok(Object.getOwnPropertyNames(attrs).join()==="0,1,2,id,data-local,title","order");
    "###,
    );
}

#[test]
fn attribute_names_do_not_replace_builtin_or_inherited_properties() {
    check(
        r###"
        for(const key of ["item","getNamedItem","length","constructor","__proto__","toString"])a.setAttribute(key,"v");
        const attrs=a.attributes;
        ok(attrs.length===7&&typeof attrs.item==="function"&&typeof attrs.getNamedItem==="function","methods");
        ok(!Object.hasOwn(attrs,"item")&&!Object.hasOwn(attrs,"__proto__")&&!Object.hasOwn(attrs,"length"),"hidden");
        ok(attrs.getNamedItem("item")===attrs[1]&&attrs.getNamedItem("constructor")===attrs[4],"reachable");
        ok(attrs.__proto__===NamedNodeMap.prototype&&attrs.constructor===NamedNodeMap,"prototype");
        const proto=Object.create(NamedNodeMap.prototype);
        Object.defineProperty(proto,"0",{get(){throw Error("index trap")}});
        Object.defineProperty(proto,"id",{get(){return this===attrs?"own getter":"wrong receiver"}});
        Object.setPrototypeOf(attrs,proto);
        ok(attrs[0]===attrs.item(0)&&attrs.id==="own getter"&&!Object.hasOwn(attrs,"id"),"shadow");
        ok(!Reflect.ownKeys(attrs).includes("id")&&"id" in attrs,"visibility");
        Object.setPrototypeOf(attrs,NamedNodeMap.prototype);
        ok(Object.hasOwn(attrs,"id")&&attrs.id===attrs[0],"restored");
    "###,
    );
}

#[test]
fn named_node_map_uses_qualified_spelling_in_xml_and_handles_reentrant_visibility() {
    check(
        r###"
        const x=new DOMParser().parseFromString('<r xmlns:p="urn:t"><e p:Key="v" Second="ok"/></r>',"application/xml");
        const e=x.documentElement.firstChild,attrs=e.attributes;
        ok(Reflect.ownKeys(attrs).join()==="0,1,p:Key,Second","XML names");
        ok(attrs["p:Key"]===e.getAttributeNodeNS("urn:t","Key")&&!Object.hasOwn(attrs,"p:key"),"qualified");
        const p=NamedNodeMap.prototype;
        let calls=0;
        Object.setPrototypeOf(attrs,new Proxy(p,{has(t,k){
            if(k==="Second"){calls++;e.removeAttribute("Second")}
            return Reflect.has(t,k);
        }}));
        ok(Object.getOwnPropertyDescriptor(attrs,"Second")===undefined&&calls===1,"removed by has");
        ok(attrs.length===1&&attrs[0].value==="v","current order");
    "###,
    );
}

#[test]
fn markup_replacements_follow_the_final_document_after_conversion() {
    check(
        r###"
        const other=d.implementation.createHTMLDocument();
        let calls=0;
        function move(doc,text){return {toString(){++calls;doc.adoptNode(m);return text}}}
        const changes=new MutationObserver(()=>{});
        changes.observe(m,{subtree:true,childList:true});
        a.innerHTML=move(other,"<b>one</b>");
        ok(a.firstChild.localName==="b"&&a.firstChild.ownerDocument===other&&a.textContent==="one","inner");
        b.outerHTML=move(d,"<u>last</u>");
        ok(b.parentNode===null&&m.lastChild.localName==="u"&&m.lastChild.ownerDocument===d,"outer");
        a.insertAdjacentHTML(move(other,"afterbegin"),"<i>start</i>");
        ok(a.firstChild.localName==="i"&&a.firstChild.ownerDocument===other,"position");
        a.insertAdjacentHTML("afterend",move(d,"<s>next</s>"));
        ok(a.nextSibling.localName==="s"&&a.nextSibling.ownerDocument===d,"markup");
        const records=changes.takeRecords();
        ok(calls===4&&records.length===4&&records[0].target===a&&records[1].target===m&&records[2].target===a&&records[3].target===m,"records");
        changes.disconnect();
    "###,
    );
}

#[test]
fn adjacent_element_and_text_preflight_the_destination_after_conversions() {
    check(
        r###"
        const other=d.implementation.createHTMLDocument(),n=other.createElement("i");
        const move=(doc,text)=>({toString(){doc.adoptNode(m);return text}});
        ok(a.insertAdjacentElement(move(other,"afterend"),n)===n&&a.nextSibling===n,"element");
        b.insertAdjacentText("beforebegin",move(d,"ok"));
        ok(b.previousSibling.nodeValue==="ok"&&b.previousSibling.ownerDocument===d,"text");
        const fresh=d.createElement("s");
        other.adoptNode(fresh);
        ok(a.insertAdjacentElement("afterend",fresh)===fresh&&a.nextSibling===fresh&&fresh.ownerDocument===d,"adopted");
        fresh.remove();ok(a.nextSibling===n,"removed");
        throws("HierarchyRequestError",()=>a.insertAdjacentElement(move(d,"afterbegin"),m));
        ok(a.parentNode===m&&m.firstChild===a,"cycle");
    "###,
    );
}

#[test]
fn batch_edits_resolve_all_arguments_after_the_last_conversion() {
    check(
        r###"
        const other=d.implementation.createHTMLDocument();
        const move=(doc,s)=>({toString(){doc.adoptNode(m);return s}});
        m.append(a,move(other,"x"),b);
        ok(m.childNodes[0]===a&&m.lastChild===b&&m.textContent==="onextwo","append");
        m.prepend(b,move(d,"y"));
        ok(m.firstChild===b&&b.nextSibling.nodeValue==="y","prepend");
        a.before(move(other,"z"));
        ok(a.previousSibling.nodeValue==="z","before");
        a.after(move(d,"p"),b);
        ok(a.nextSibling.nodeValue==="p"&&a.nextSibling.nextSibling===b,"after");
        a.replaceWith(b,move(other,"q"));
        ok(!a.parentNode&&b.nextSibling.nodeValue==="q","replace");
        m.replaceChildren(move(d,"v"),b);
        ok(m.firstChild.nodeValue==="v"&&m.lastChild===b&&b.ownerDocument===d,"replaceChildren");
    "###,
    );
}

#[test]
fn moving_an_earlier_argument_cannot_insert_its_old_arena_copy() {
    check(
        r###"
        const other=d.implementation.createHTMLDocument();
        const detached=d.createElement("i"),external=other.createElement("u");
        const convert={toString(){other.adoptNode(detached);return "b"}};
        m.insertBefore(detached,b);
        m.append("a",detached,convert);
        ok(detached.ownerDocument===d&&detached.previousSibling.nodeValue==="a"&&m.lastChild.nodeValue==="b","adopted back");
        m.lastChild.remove();detached.previousSibling.remove();detached.remove();
        ok(m.firstChild===a&&m.lastChild===b,"clean");
        m.append(external,{toString(){d.adoptNode(external);return "x"}});
        ok(m.lastChild.nodeValue==="x"&&external.previousSibling===b,"adopt before preflight");
        const f=d.createDocumentFragment(),n=d.createElement("i");f.append(n);
        m.prepend(f,{toString(){other.adoptNode(m);return ""}});
        ok(!f.firstChild&&n.parentNode===m&&n.ownerDocument===other&&f.ownerDocument===d,"the receiver's document wins");
    "###,
    );
}

#[test]
fn tree_edits_check_arguments_and_reject_attribute_nodes_without_stringifying() {
    check(
        r###"
        let n=0;
        const s={toString(){n++;return "beforeend"}};
        for(const name of ["insertAdjacentHTML","insertAdjacentElement","insertAdjacentText"]){
            throws("TypeError",()=>m[name](s));
            throws("TypeError",()=>m[name].call(d,s,s));
        }
        ok(n===0,"arity and receiver");
        const attr=a.attributes.id;
        attr.toString=()=>{throw Error("attribute coercion")};
        for(const f of [()=>m.append(attr),()=>m.prepend("x",attr),()=>a.before(attr),()=>m.replaceChildren(attr)])
            throws("HierarchyRequestError",f);
        ok(m.childNodes.length===2&&m.firstChild===a&&m.lastChild===b&&attr.ownerElement===a,"unchanged");
    "###,
    );
}

#[test]
fn node_iterators_follow_their_root_and_reference_across_documents() {
    check(
        r###"
        const other=d.implementation.createHTMLDocument();
        const all=d.createNodeIterator(m), children=d.createNodeIterator(a);
        const outside=d.createNodeIterator(d.body,1), walk=d.createTreeWalker(m);
        ok(all.nextNode()===m&&all.nextNode()===a&&all.nextNode()===a.firstChild,"start");
        ok(children.nextNode()===a&&children.nextNode()===a.firstChild,"descendant");
        ok(children.previousNode()===a.firstChild&&children.pointerBeforeReferenceNode,"before");
        ok(outside.nextNode()===d.body&&outside.nextNode()===m&&outside.nextNode()===a,"outside");
        ok(walk.nextNode()===a,"walker");
        other.adoptNode(m);
        ok(all.referenceNode===a.firstChild&&!all.pointerBeforeReferenceNode,"current");
        ok(children.referenceNode===a.firstChild&&children.nextNode()===a.firstChild,"nested");
        ok(outside.referenceNode===d.body&&outside.nextNode()===null,"source");
        ok(walk.nextNode()===a.firstChild&&all.nextNode()===b,"next");
        b.remove();
        ok(all.referenceNode===a.firstChild&&all.nextNode()===null,"removal");
        d.adoptNode(m);
        ok(all.previousNode()===a.firstChild&&children.previousNode()===a.firstChild,"back");
        a.firstChild.remove();
        ok(children.referenceNode===a&&all.referenceNode===a,"repair");
    "###,
    );
}

#[test]
fn iterator_transfer_reserves_slots_before_any_adoption() {
    check(
        r###"
        const other=d.implementation.createHTMLDocument(),held=[];
        for(let i=0;i<255;++i)held.push(other.createNodeIterator(other.body));
        const first=d.createNodeIterator(a),last=d.createNodeIterator(b);
        const records=new MutationObserver(()=>{});
        records.observe(d.body,{childList:true});
        throws("QuotaExceededError",()=>other.adoptNode(m));
        ok(m.parentNode===d.body&&m.ownerDocument===d&&a.ownerDocument===d,"source intact");
        ok(first.nextNode()===a&&last.nextNode()===b&&records.takeRecords().length===0,"unchanged");
        // import does not take a cursor, and the unused last slot is returned.
        ok(other.importNode(m,true).ownerDocument===other,"import");
        held.push(other.createNodeIterator(other));
        throws("QuotaExceededError",()=>other.adoptNode(b));
        ok(held[0].nextNode()===other.body&&held[255].nextNode()===other,"last slot");
        records.disconnect();
    "###,
    );
}

#[test]
fn an_iterator_can_move_its_own_root_from_inside_a_filter() {
    check(
        r###"
        const other=d.implementation.createHTMLDocument();
        let calls=0;
        const it=d.createNodeIterator(m,1,node=>{
            ++calls;
            if(node===a)other.adoptNode(m);
            if(node===b)d.adoptNode(m);
            return node===m?3:1;
        });
        ok(it.nextNode()===a&&it.referenceNode===a&&a.ownerDocument===other,"to inert");
        ok(it.nextNode()===b&&it.referenceNode===b&&b.ownerDocument===d,"back");
        ok(it.nextNode()===null&&calls===3,"once");
        b.remove();
        ok(it.referenceNode===a.firstChild&&it.previousNode()===a,"removal after transfer");
    "###,
    );
}

#[test]
fn iterator_factories_check_receiver_and_call_functions_as_web_idl_callbacks() {
    check(
        r###"
        const f=NodeFilter;
        let calls=0;
        function callback(n){"use strict";ok(this===undefined,"callback this");return n===m?f.FILTER_SKIP:1}
        const obj={acceptNode(n){ok(this===obj,"object this");return 1}};
        for(const name of ["createNodeIterator","createTreeWalker"]){
            const show={valueOf(){++calls;return 1}};
            throws("TypeError",()=>d[name].call(a,m,show));
            throws("TypeError",()=>d[name].call({},m,show));
            throws("TypeError",()=>d[name].call(Object.create(Document.prototype),m,show));
            ok(calls===0,"no coercion");
            ok(d[name](m,1,callback).nextNode()===a,"function filter");
            ok(d[name](m,1,obj).nextNode()!==null,"object filter");
        }
    "###,
    );
}

#[test]
fn a_filter_cannot_leave_an_iterator_outside_its_moved_tree() {
    check(
        r###"
        const other=d.implementation.createHTMLDocument();
        const it=d.createNodeIterator(m,1,n=>{
            if(n===a)a.remove();
            return 1;
        });
        ok(it.nextNode()===m&&it.nextNode()===a,"candidate");
        ok(it.referenceNode===m&&a.parentNode===null,"same root");
        other.adoptNode(m);
        ok(it.nextNode()===b&&b.ownerDocument===other&&a.ownerDocument===d,"next");
        const moved=other.createNodeIterator(m,1,n=>{
            if(n===b)d.adoptNode(b);
            return 1;
        });
        ok(moved.nextNode()===m&&moved.nextNode()===b&&moved.referenceNode===m,"transferred candidate");
        ok(moved.nextNode()===null&&b.ownerDocument===d,"current tree");
    "###,
    );
}

#[test]
fn qualified_xml_attributes_retain_exact_values_across_removal_and_adoption() {
    check(
        r###"
        const doc=new DOMParser().parseFromString('<r xmlns:p="urn:p" ID="A" id="a" p:Key="B" p:key="b"/>',"application/xml");
        const e=doc.documentElement;
        const upper=e.attributes.ID, lower=e.attributes.id;
        const first=e.getAttributeNodeNS("urn:p","Key"),last=e.getAttributeNodeNS("urn:p","key");
        ok(upper!==lower&&upper.value==="A"&&lower.value==="a","separate plain values");
        ok(first!==last&&first.value==="B"&&last.value==="b","separate qualified values");
        ok(!e.hasAttribute("Id")&&e.getAttribute("p:KEY")===null,"case");
        e.setAttribute("id","later");e.setAttribute("p:key","second");
        ok(upper.value==="A"&&lower.value==="later"&&first.value==="B"&&last.value==="second","write");
        ok(e.attributes.length===5&&e.getAttributeNS("urn:p","key")==="second","no duplicate");
        d.adoptNode(e);
        e.removeAttribute("id");e.removeAttribute("p:key");
        ok(lower.ownerElement===null&&last.ownerElement===null&&lower.value==="later"&&last.value==="second","detached");
        ok(upper.ownerElement===e&&first.ownerElement===e&&e.attributes.ID===upper&&e.attributes["p:Key"]===first,"other values");
        ok(!e.hasAttribute("id")&&!e.hasAttributeNS("urn:p","key"),"removed");
    "###,
    );
}

#[test]
fn attribute_mutations_preserve_case_in_foreign_content_and_fold_on_html() {
    check(
        r###"
        const x=d.createElementNS("http://www.w3.org/2000/svg","svg");
        x.setAttribute("viewBox","1");x.setAttribute("viewbox","2");
        ok(x.getAttribute("viewBox")==="1"&&x.getAttribute("viewbox")==="2","viewBox");
        ok(!x.hasAttribute("VIEWBOX")&&x.toggleAttribute("viewBox")===false,"toggle only matching case");
        ok(x.attributes.length===1&&x.attributes.viewbox.value==="2","remaining");
        x.setAttribute("p:literal","v");
        ok(x.getAttributeNS(null,"p:literal")==="v"&&x.attributes["p:literal"].prefix===null,"literal");
        a.setAttribute("ID","one");a.setAttribute("Id","two");
        ok(a.id==="two"&&a.attributes.length===1&&a.attributes.id.value==="two","html");
        ok(!a.toggleAttribute("iD")&&!a.hasAttribute("id"),"folding");
    "###,
    );
}

#[test]
fn required_attribute_arguments_are_checked_before_conversion() {
    check(
        r###"
        let n=0;
        const move={toString(){++n;return "name"}};
        for(const name of ["getAttribute","setAttribute","hasAttribute","removeAttribute","toggleAttribute"])
            throws("TypeError",()=>a[name]());
        throws("TypeError",()=>a.setAttribute(move));
        ok(n===0&&!a.hasAttribute("undefined")&&!a.hasAttribute("name"),"no conversions");
        a.setAttribute(undefined,undefined);
        ok(a.getAttribute(undefined)==="undefined","explicit undefined");
        a.removeAttribute(undefined);
        ok(a.attributes.length===1,"removed");
    "###,
    );
}

#[test]
fn foreign_qualified_names_obey_the_existing_attribute_quota() {
    check(
        r###"
        const x=d.createElementNS("http://www.w3.org/2000/svg","svg");
        x.setAttribute("Key","old");
        for(let i=1;i<1024;++i)x.setAttribute("f"+i,"v");
        throws("RangeError",()=>x.setAttribute("key","new"));
        throws("RangeError",()=>x.toggleAttribute("KEY"));
        x.setAttribute("Key","changed");
        ok(x.getAttributeNames().length===1024&&x.getAttribute("Key")==="changed"&&!x.hasAttribute("key"),"at cap");
        x.removeAttribute("Key");
        x.setAttribute("key","after");
        ok(x.getAttribute("key")==="after"&&!x.hasAttribute("Key"),"reclaimed");
    "###,
    );
}

#[test]
fn attribute_node_removal_requires_the_current_handle_and_not_just_the_name() {
    check(
        r###"
        const attr=a.attributes.id, other=b.attributes.id;
        const mo=new MutationObserver(()=>{});
        mo.observe(a,{attributes:true,attributeOldValue:true});
        throws("NotFoundError",()=>a.removeAttributeNode(other));
        throws("TypeError",()=>a.removeAttributeNode({name:"id",ownerElement:a}));
        throws("TypeError",()=>a.removeAttributeNode(null));
        throws("TypeError",()=>a.removeAttributeNode.call(d,attr));
        ok(mo.takeRecords().length===0&&a.attributes.id===attr,"preflight");
        ok(a.removeAttributeNode(attr)===attr&&attr.ownerElement===null&&attr.value==="a","removed object");
        a.id="new";
        throws("NotFoundError",()=>a.removeAttributeNode(attr));
        ok(a.attributes.id!==attr&&a.id==="new","detached");
        const rs=mo.takeRecords();
        ok(rs.length===2&&rs[0].oldValue==="a"&&rs[1].oldValue===null&&rs[0].attributeName==="id","exactly once");
        mo.disconnect();
    "###,
    );
}

#[test]
fn map_removal_returns_detached_attributes_and_preserves_surviving_names() {
    check(
        r###"
        const e=new DOMParser().parseFromString('<r xmlns:p="u"><x p:k="a" k="b" p:K="c"/></r>',"application/xml").documentElement.firstChild;
        const map=e.attributes,first=map[0],local=map[1],upper=map[2];
        throws("NotFoundError",()=>map.removeNamedItem("K"));
        throws("NotFoundError",()=>map.removeNamedItemNS("other","k"));
        ok(map.removeNamedItemNS("u","k")===first&&first.value==="a"&&first.ownerElement===null,"ns");
        ok(map[0]===local&&map[1]===upper&&map.length===2,"indexes");
        ok(map.removeNamedItem("p:K")===upper&&upper.value==="c"&&upper.namespaceURI==="u","qualified");
        const y=e.removeAttributeNS(null,"k");
        ok(y===undefined&&local.ownerElement===null&&map.length===0,"local");
        ok(e.removeAttributeNS("u","missing")===undefined,"missing");
        throws("NotFoundError",()=>map.removeNamedItem("k"));
    "###,
    );
}

#[test]
fn attribute_removers_use_captured_operations_and_convert_before_lookup() {
    check(
        r###"
        const other=d.implementation.createHTMLDocument();
        let calls=0;
        const arg=(to,name)=>({toString(){++calls;to.adoptNode(m);return name}});
        const map=a.attributes, id=map.id;
        const elemRemove=Element.prototype.removeAttributeNode;
        const nsRemove=Element.prototype.removeAttributeNS;
        const byName=NamedNodeMap.prototype.removeNamedItem;
        const byNs=NamedNodeMap.prototype.removeNamedItemNS;
        function trap(){throw Error("page hook")}
        Element.prototype.removeAttribute=trap;
        Element.prototype.getAttributeNode=trap;
        NamedNodeMap.prototype.getNamedItemNS=trap;
        Object.defineProperty(Attr.prototype,"name",{get:trap});
        Object.defineProperty(Attr.prototype,"ownerElement",{get:trap});
        for(const [f,self] of [[nsRemove,a],[byNs,map]]){
            throws("TypeError",()=>f.call(self,arg(other,"")));
            throws("TypeError",()=>f.call({},arg(other,""),"x"));
        }
        throws("TypeError",()=>byName.call({},arg(other,"")));
        ok(calls===0,"no coercion");
        ok(byName.call(map,arg(other,"ID"))===id&&id.ownerDocument===other&&a.id==="","name");
        a.id="v";
        ok(byNs.call(map,arg(d,""),arg(other,"id")).value==="v"&&a.id==="","namespace");
        a.id="last";
        nsRemove.call(a,null,arg(d,"id"));
        ok(!a.hasAttribute("id")&&a.ownerDocument===d&&calls===4,"element");
        const bId=b.attributes.id;
        ok(elemRemove.call(b,bId)===bId&&b.id==="","handle");
    "###,
    );
}

#[test]
fn removing_a_missing_content_attribute_preserves_the_idl_handler() {
    check(
        r###"
        let n=0;
        const fn=()=>{++n};
        a.onclick=fn;
        a.removeAttribute("onclick");
        a.removeAttributeNS(null,"onclick");
        a.dispatchEvent(new Event("click"));
        ok(n===1&&a.onclick===fn,"retained");
        a.setAttribute("onclick","void 0");
        a.onclick=fn;
        a.attributes.removeNamedItem("ONCLICK");
        a.dispatchEvent(new Event("click"));
        ok(n===1&&a.onclick===null,"removed");
    "###,
    );
}

#[test]
fn single_node_edits_reject_attributes_without_detaching_children() {
    check(
        r###"
        const attr=a.attributes.id, frag=d.createDocumentFragment(), i=d.createElement("i");
        frag.append(i);
        const mo=new MutationObserver(()=>{});
        mo.observe(m,{childList:true,subtree:true,attributes:true});
        for(const f of [()=>m.appendChild(attr),()=>m.insertBefore(attr,a),
                ()=>m.replaceChild(attr,b),()=>m.moveBefore(attr,null),()=>frag.appendChild(attr),
                ()=>attr.appendChild(i),()=>attr.insertBefore(a,null),()=>attr.replaceChild(b,a)])
            throws("HierarchyRequestError",f);
        for(const f of [()=>m.removeChild(attr),()=>attr.removeChild(b),
                ()=>m.insertBefore(frag,attr),()=>m.replaceChild(frag,attr),()=>m.moveBefore(b,attr)])
            throws("NotFoundError",f);
        ok(m.firstChild===a&&m.lastChild===b&&frag.firstChild===i&&attr.ownerElement===a,"tree");
        ok(mo.takeRecords().length===0&&attr.normalize()===undefined,"no mutation");
        mo.disconnect();
    "###,
    );
}

#[test]
fn attribute_tree_arguments_preserve_brand_checks_and_preflight_order() {
    check(
        r###"
        const detached=a.removeAttributeNode(a.attributes.id);
        const bogus=Object.create(Attr.prototype);
        for(const f of [()=>m.insertBefore(detached),()=>m.replaceChild(detached,null),
                ()=>m.insertBefore(detached,{}),()=>m.moveBefore(detached,{}),
                ()=>detached.appendChild(null),()=>detached.removeChild(),()=>m.appendChild(bogus),
                ()=>m.removeChild(bogus),()=>m.insertBefore({},detached)])
            throws("TypeError",f);
        const foreignParent=d.createElement("i");
        for(const f of [()=>foreignParent.replaceChild(detached,b),()=>m.insertBefore(detached,detached),
                ()=>m.replaceChild(a,detached),()=>m.removeChild(detached)])
            throws("NotFoundError",f);
        throws("HierarchyRequestError",()=>m.insertBefore(m,detached));
        throws("HierarchyRequestError",()=>m.appendChild(detached));
        throws("HierarchyRequestError",()=>a.firstChild.insertBefore(b,detached));
        ok(detached.normalize()===undefined&&detached.value==="a"&&m.firstChild===a&&m.lastChild===b,"detached");
        ok(m.appendChild(a,detached)===a&&m.removeChild(a,detached)===a,"extra arguments ignored");
    "###,
    );
}

#[test]
fn attribute_order_uses_original_spelling_even_when_local_names_only_differ_in_case() {
    check(
        r###"
        const x=new DOMParser().parseFromString('<r xmlns:p="u" xmlns:P="v" p:Key="a" p:key="b" P:key="c"/>',"application/xml");
        const e=x.documentElement, a1=e.attributes["p:Key"],a2=e.attributes["p:key"],a3=e.attributes["P:key"];
        for(const [first,last] of [[a1,a2],[a2,a3],[a1,a3]]) {
            ok(first.compareDocumentPosition(last)===36&&last.compareDocumentPosition(first)===34,"order");
        }
        d.adoptNode(e);
        e.removeAttributeNode(a1);
        ok(a2.compareDocumentPosition(a3)===36&&a3.compareDocumentPosition(a2)===34,"survivors");
        ok(a2.namespaceURI==="u"&&a3.namespaceURI==="v","case-sensitive prefixes");
    "###,
    );
}

#[test]
fn adopt_validation_follows_custom_elements_and_authored_error_messages() {
    check(
        r###"
      m.innerHTML='<form><input><x-score name="score"></x-score></form>';
      class Field extends HTMLElement {
        static formAssociated=true;
        constructor(){super();this.internals=this.attachInternals()}
      }
      customElements.define("x-score",Field);
      const f=m.firstChild, i=f.firstChild, x=f.lastChild, c=x.internals;
      const elsewhere=new DOMParser().parseFromString("<p></p>","text/html");
      const validity=i.validity, list=f.elements;
      i.setCustomValidity("not yet");
      c.setFormValue("42");c.setValidity({valueMissing:true},"score required");
      c.states.add("pending");
      ok(list.length===2,"original membership");
      ok(!elsewhere.importNode(i).validity.customError,"import copies no error");
      elsewhere.adoptNode(f);
      ok(i.validity===validity && validity.customError && i.validationMessage==="not yet","authored error");
      ok(list.length===2 && list[1]===x && c.form===f && c.willValidate,"membership");
      ok(c.validity.valueMissing && c.validationMessage==="score required","internals");
      ok(x.matches(":state(pending)") && x.matches(":invalid"),"selectors");
      c.setFormValue("43");
      m.append(d.adoptNode(f));
      ok(f.elements[1]===x && !f.checkValidity(),"return");
      i.setCustomValidity("");c.setValidity({});c.states.delete("pending");
      ok(f.checkValidity() && !x.matches(":state(pending)"),"clear");
    "###,
    );
}

#[test]
fn adopt_validation_preflights_combined_custom_entry_bytes_before_moving_anything() {
    check(
        r###"
      m.innerHTML='<form><x-note name="a"></x-note></form><form><x-note name="b"></x-note></form>';
      class Field extends HTMLElement {
        static formAssociated=true;
        constructor(){super();this.i=this.attachInternals()}
      }
      customElements.define("x-note",Field);
      const first=m.firstChild,second=m.lastChild, remote=new DOMParser().parseFromString("<p></p>","text/html");
      const a1=first.firstChild, b1=second.firstChild;
      // One named entry costs its UTF-8 strings plus 16 bytes in the native registry.
      a1.i.setFormValue("é".repeat(1000).repeat(4000));
      remote.adoptNode(first);
      b1.i.setFormValue("é".repeat(1000).repeat(4500));
      throws("QuotaExceededError",()=>remote.adoptNode(second));
      ok(second.parentNode===m && second.ownerDocument===d,"atomic root");
      ok(b1.ownerDocument===d && b1.i.form===second && second.elements[0]===b1,"atomic children");
      a1.i.setFormValue("small");
      remote.adoptNode(second);
      ok(b1.ownerDocument===remote && b1.i.form===second,"retry");
    "###,
    );
}

#[test]
fn transfer_files_are_branded_and_keep_mixed_item_order_and_identity() {
    check(
        r#"
        const t=new DataTransfer(), items=t.items, input=d.createElement("input");
        input.type="file";
        const f=new File(["hello"],"a.txt",{type:"text/plain"});
        const g=new File(["x"],"b.txt",{type:"text/plain"});
        const a1=items.add(f), text=items.add("v","text/plain"), a2=items.add(g);
        ok(items[0]===a1 && items[1]===text && items[2]===a2,"mixed order");
        ok(a1.kind==="file" && a1.type==="text/plain" && a1.getAsFile()===f,"file");
        ok(text.getAsFile()===null && t.getData("text")==="v","text");
        ok(t.files instanceof FileList && t.files.item(1)===g && t.files[0]===f,"files");
        ok(t.types.join()==="text/plain,Files","types");
        input.files=t.files;
        items.remove(0);
        ok(a1.getAsFile()===null && items[0]===text && items[1]===a2 && a2.getAsFile()===g,"identity");
        t.clearData();
        ok(t.items.length===1 && t.items[0]===a2 && t.files[0]===g,"string clear");
        items.clear();
        ok(!items.length && !t.files.length && !t.types.length && a2.getAsFile()===null,"clear");
        ok(input.files[0]===f && input.files[1]===g,"assigned list");
    "#,
    );
}

#[test]
fn transfer_file_limits_are_atomic_and_use_real_file_metadata() {
    check(
        r#"
        const t=new DataTransfer(), items=t.items;
        const file=new File([new Uint8Array(16777216)],"big",{type:"image/gif"});
        const small=new File(["x"],"small"), zero=new File([],"empty");
        const trap=()=>{throw Error("public file operation")};
        for(const key of ["name","size","type"])Object.defineProperty(file,key,{get:trap});
        const view=FileList;
        globalThis.FileList=trap;
        const item=items.add(file);
        ok(t.files instanceof view && t.files[0]===file && item.type==="image/gif","private");
        throws("QuotaExceededError",()=>items.add(small));
        throws("TypeError",()=>items.add(new Blob([])));
        throws("TypeError",()=>items.add(Object.create(File.prototype)));
        ok(t.files.length===1 && items.length===1,"atomic");
        items.remove(0);
        items.add(small);
        for(let i=1;i<32;i++)items.add(zero);
        throws("QuotaExceededError",()=>items.add(zero));
        for(let i=0;i<32;i++)items.add("v","text/"+i);
        throws("QuotaExceededError",()=>items.add("too many","more"));
        ok(items.length===64 && t.files.length===32,"combined cap");
        items.clear();
        ok(items.add(file).getAsFile()===file,"reclaimed");
    "#,
    );
}

#[test]
fn transfer_writable_file_references_cannot_be_spoofed_by_public_getters() {
    check(
        r#"
        const t=new DataTransfer(), file=new File(["a"],"x");
        const trap=()=>{throw Error("public read")};
        const list=t.items, added=list.add(file);
        Object.defineProperty(list,"length",{get:trap});
        Object.defineProperty(added,"type",{get:trap});
        Object.defineProperty(added,"kind",{get:trap});
        const files=t.files;
        Object.defineProperty(files,"length",{get:trap});
        files[Symbol.iterator]=trap;
        const field=d.createElement("input");field.type="file";field.files=files;
        list.remove(0);
        ok(added.getAsFile()===null && !t.files.length && field.files[0]===file,"snapshot");
    "#,
    );
}

#[test]
fn namespace_methods_use_real_nodes_and_observe_current_ancestry() {
    check(
        r###"
const doc=new DOMParser().parseFromString(
    '<root xmlns:P="urn:upper"><a xmlns:p="urn:one"><b><!--comment--></b></a><c xmlns:p="urn:two"/></root>',
    "text/xml");
const child=doc.documentElement.firstChild.firstChild,comment=child.firstChild;
ok(comment.lookupNamespaceURI("p")==="urn:one"&&child.lookupPrefix("urn:upper")==="P","initial");
doc.documentElement.lastChild.appendChild(child);
ok(comment.lookupNamespaceURI("p")==="urn:two"&&child.lookupPrefix("urn:one")===null,"moved");
let reads=0;
const uri={toString(){reads++;return "urn:two"}};
throws("TypeError",()=>Node.prototype.lookupPrefix.call({},uri));
ok(!reads&&comment.lookupPrefix(uri)==="p"&&reads===1,"conversion");
child.remove();
ok(comment.lookupNamespaceURI("p")===null&&child.isDefaultNamespace(null),"detached");
const dt=document.implementation.createDocumentType("example");
ok(dt.lookupPrefix("urn:upper")===null&&dt.lookupNamespaceURI(null)===null,"doctype");
"###,
    );
}

#[test]
fn attribute_values_match_chromium() {
    check(concat!(
        "const result=",
        include_str!("../../../tests/compat/attr-values.js"),
        ";ok(result==='null|[]|7|true|old|true|new|private|new|5|[first][null][][7][null]|true|true|moved|moved',result);"
    ));
}

#[test]
fn attribute_writes_use_the_original_receiver_and_enforce_caps() {
    check(
        r###"
        const set=Object.getOwnPropertyDescriptor(Attr.prototype,'value').set;
        const id=a.attributes.id;
        let calls=0;
        const converted={toString(){++calls;return "b"}};
        throws("TypeError",()=>set.call({},converted));
        throws("TypeError",()=>set.call(Object.create(Attr.prototype),converted));
        throws("TypeError",()=>{id.value=Symbol()});
        ok(calls===0 && a.id==="a","brand and conversion");
        Object.defineProperty(Attr.prototype,"ownerElement",{get(){throw Error("public hook")}});
        Element.prototype.setAttribute=()=>{throw Error("public hook")};
        set.call(id,converted);
        ok(a.id==="b" && calls===1 && d.getElementById("b")===a,"live id");
        const max="é".repeat(1<<19); // 1 MiB in UTF-8
        id.value=max;
        throws("RangeError",()=>{id.value=max+"x"});
        ok(id.value.length===max.length,"attached cap");
        a.removeAttribute("id");
        id.value="saved";
        throws("RangeError",()=>{id.textContent=max+"x"});
        ok(id.nodeValue==="saved" && !a.hasAttribute("id"),"detached cap");
    "###,
    );
}

#[test]
fn attribute_writes_preserve_namespaces_and_identity() {
    check(
        r###"
        const doc=new DOMParser().parseFromString('<r xmlns:p="urn:p" p:x="a" x="b"/>',"application/xml");
        const r=doc.documentElement, attr=r.getAttributeNodeNS("urn:p","x");
        attr.value="c";
        ok(attr===r.getAttributeNode("p:x") && r.getAttribute("p:x")==="c" && r.getAttribute("x")==="b","prefix");
        r.removeAttributeNode(attr);
        attr.textContent="private";
        ok(attr.namespaceURI==="urn:p" && attr.value==="private" && r.getAttributeNode("p:x")===null,"detached");
    "###,
    );
}

#[test]
fn motion_keyframes_timing_handles_and_limits() {
    check(
        r###"
    ok(d.timeline===d.timeline && d.timeline instanceof DocumentTimeline,"timeline");
    const e=new KeyframeEffect(a,{opacity:[0,.5,1],marginLeft:['1px','5px']},{duration:200,iterations:2,direction:'alternate'});
    const k=e.getKeyframes();
    ok(k.length===3&&k[1].computedOffset===.5&&k[2].marginLeft==='5px',"spacing");
    k[1].opacity=9;
    ok(e.getKeyframes()[1].opacity==="0.5","snapshot");
    let x=new Animation(e);
    ok(x.currentTime===null&&x.playState==="idle","idle");
    x.pause();x.currentTime=250;
    const c=e.getComputedTiming();
    ok(c.currentIteration===1&&c.progress===.75&&c.endTime===400,"timing");
    ok(a.getAnimations()[0]===x&&m.getAnimations().length===0&&m.getAnimations({subtree:true})[0]===x,"scope");
    e.target=b;
    ok(a.getAnimations().length===0&&b.getAnimations()[0]===x,"retarget");
    x.finish();
    const p=x.finished;
    ok(d.getAnimations().length===0,"non-filling");
    x.play();ok(x.finished!==p,"fresh finished promise");
    x.cancel();
    throws("TypeError",()=>e.updateTiming({duration:-1}));
    throws("TypeError",()=>a.animate([{offset:.8},{offset:.2}],20));
    throws("QuotaExceededError",()=>a.animate(Array(129),20));
    throws("QuotaExceededError",()=>a.animate({"--word":Array(70).fill("a".repeat(16000))},20));
    throws("InvalidStateError",()=>new Animation(new KeyframeEffect(a,null,{duration:10,iterations:Infinity})).finish());
    ok(d.getAnimations().length===0,"no leak");
    // Motion samples its springs every 10 ms, and a grid moves all of its cells.
    const easing="linear("+Array.from({length:2000},(_,i)=>(i/1999).toFixed(4)).join(", ")+")";
    const long=a.animate({opacity:[0,1]},{duration:20000,easing});
    ok(long.effect.getTiming().easing===easing,"sampled easing");
    const cells=Array.from({length:600},()=>m.appendChild(d.createElement("p")).animate({opacity:[0,1]},20));
    ok(m.getAnimations({subtree:true}).length===601,"many");
    long.cancel();cells.forEach(x=>x.cancel());
    ok(d.getAnimations().length===0,"all gone");
    "###,
    );
}

#[test]
fn motion_overall_progress_and_timeline_duration() {
    check(
        r###"
    ok(d.timeline.duration===null && new DocumentTimeline().duration===null && new DocumentTimeline({originTime:5}).duration===null,"document timeline duration");
    throws("TypeError",()=>AnimationTimeline.prototype.duration.get.call({}));
    const now=d.timeline.currentTime;
    const none=new Animation(null);
    ok(none.overallProgress===null && none.currentTime===null,"no effect");
    none.startTime=now;
    ok(none.overallProgress===null,"no effect with time");
    const x=new Animation(new KeyframeEffect(a,null,{duration:200}));
    ok(x.overallProgress===null,"unresolved time");
    x.playbackRate=2;x.startTime=now-50;
    ok(x.currentTime===100 && x.overallProgress===.5,"ratio");
    x.startTime=now-100;
    ok(x.currentTime===200 && x.overallProgress===1,"clamped");
    x.startTime=now-150;
    ok(x.currentTime===200 && x.overallProgress===1,"still one");
    const zero=new Animation(new KeyframeEffect(a,null,{duration:0}));
    zero.startTime=now+20000;
    ok(zero.currentTime<0 && zero.overallProgress===0,"zero end negative");
    zero.startTime=now;
    ok(zero.currentTime===0 && zero.overallProgress===1,"zero end zero");
    zero.startTime=now-20000;
    ok(zero.currentTime===0 && zero.overallProgress===1,"zero end positive");
    const inf=new Animation(new KeyframeEffect(a,null,{duration:10,iterations:Infinity}));
    inf.startTime=now-20000;
    ok(inf.currentTime>0 && inf.overallProgress===0,"infinite end");
    const delayed=new Animation(new KeyframeEffect(a,null,{duration:200,delay:100,endDelay:100}));
    delayed.pause();delayed.currentTime=200;
    ok(delayed.overallProgress===.5,"delay and end delay");
    delayed.currentTime=-100;
    ok(delayed.overallProgress===0,"clamp low");
    delayed.currentTime=1000;
    ok(delayed.overallProgress===1,"clamp high");
    delayed.effect=null;
    ok(delayed.overallProgress===null,"detached effect");
    const live=new DocumentTimeline({originTime:10});
    ok(live.currentTime!==null && live.duration===null,"live timeline");
    "###,
    );
}

#[test]
fn layout_observers_keep_distinct_receivers_and_convert_box_once() {
    check(
        r###"
    const r=new ResizeObserver(()=>{}), i=new IntersectionObserver(()=>{},{threshold:[1,.5,0]});
    let reads=0;
    const options={get box(){++reads;return {toString(){return 'border-box'}}}};
    throws('TypeError',()=>r.observe.call(i,a,options));
    ok(!reads,'invalid receiver before converting options');
    r.observe(a,options);
    i.observe(a);
    ok(reads===1 && i.thresholds.join()==='0,0.5,1','options');
    for(const [x,y] of [[r,i],[i,r]]){
        throws('TypeError',()=>x.unobserve.call(y,a));
        throws('TypeError',()=>x.disconnect.call(y));
        x.unobserve(a); x.disconnect();
    }
    throws('TypeError',()=>r.observe(a,{box:null}));
    ok(Object.prototype.toString.call(i)==='[object IntersectionObserver]','tag');
    "###,
    );
}

#[test]
fn registry_checks_required_arguments_and_accepts_explicit_undefined_as_a_name() {
    check(
        r###"
    const ce=customElements;
    throws('TypeError',()=>ce.get());
    throws('TypeError',()=>ce.getName({}));
    throws('TypeError',()=>ce.define('missing'));
    ok(ce.get(undefined)===undefined&&ce.getName(class {})===null,'unregistered');
    globalThis.asyncResult=false;
    ce.whenDefined().catch(e=>globalThis.asyncResult=e instanceof TypeError);
    "###,
    );
}

#[test]
fn transfer_conversion_cannot_write_after_a_missing_or_invalid_argument() {
    check(
        r###"
    const dt=new DataTransfer();
    dt.setData('text','old');
    throws('TypeError',()=>dt.setData('text'));
    throws('TypeError',()=>dt.setData('text',Symbol()));
    throws('TypeError',()=>dt.getData());
    throws('TypeError',()=>dt.clearData(Symbol()));
    let reads=0;
    throws('TypeError',()=>dt.setData.call({}, {toString(){++reads}},'x'));
    ok(!reads&&dt.getData('text/plain')==='old','write stays atomic');
    "###,
    );
}

#[test]
fn manual_slots_keep_first_occurrence_and_reject_non_dictionary_options() {
    check(
        r###"
    const host=d.createElement("div"),s=d.createElement("slot");
    const root=host.attachShadow({mode:"open",slotAssignment:"manual"});
    root.append(s);host.append(a,b);
    s.assign(b,a,b,a);
    ok(s.assignedElements(null).map(e=>e.id).join()==="b,a","dedup and order");
    throws("TypeError",()=>s.assignedNodes(true));
    throws("TypeError",()=>s.assign(a,d.createComment("x")));
    ok(s.assignedNodes().length===2,"atomic");
    "###,
    );
}

#[test]
fn form_controls_preserve_validity_and_form_data_on_conversion_errors() {
    check(
        r###"
    class Field extends HTMLElement{
        static formAssociated=true;
        constructor(){super();this.ctl=this.attachInternals()}
    }
    customElements.define("x-field",Field);
    m.innerHTML='<form><x-field name=f></x-field><input name=n value=old></form>';
    const f=m.firstChild,x=f.firstChild,c=x.ctl,n=f.lastChild, controls=f.elements;
    c.setFormValue("kept");throws("TypeError",()=>c.setFormValue());
    c.setValidity({customError:true},0);
    ok(c.validationMessage==="0"&&!f.checkValidity(),"stringify");
    throws("TypeError",()=>c.setValidity({customError:true},{toString:()=>""}));
    throws("TypeError",()=>c.setValidity(true));
    c.setValidity(null,"ignored");
    ok(c.validationMessage===""&&f.checkValidity(),"clear");
    n.value="changed";n.remove();ok(controls.length===1,"remove");
    f.prepend(n);f.reset();
    ok(controls[0]===n&&n.value==="old","reset and ordering");
    "###,
    );
}

#[test]
fn file_reader_handles_empty_files_and_requires_progress_event_type() {
    check(
        r###"
    throws("TypeError",()=>new ProgressEvent());
    const r=new FileReader(),f=new File([], "empty.txt",{type:"text/plain"});
    globalThis.asyncResult=false;
    r.onloadend=()=>globalThis.asyncResult=r.readyState===FileReader.DONE&&r.result===""&&r.error===null;
    r.readAsText(f);
    "###,
    );
}

#[test]
fn label_lookup_follows_custom_element_upgrade_and_ignores_template_contents() {
    check(
        r###"
    m.innerHTML='<form><label><template><input></template><x-labelled id=q></x-labelled><input id=fallback></label><label for=q></label></form>';
    const f=m.firstChild,l=f.firstChild,x=d.getElementById("q"),i=d.getElementById("fallback");
    ok(l.control===i,"skip template");
    class Field extends HTMLElement{
        static formAssociated=true;
        constructor(){super();this.ctl=this.attachInternals()}
    }
    customElements.define("x-labelled",Field);
    ok(l.control===x&&l.form===f&&f.lastChild.control===x,"upgrade");
    ok(x.ctl.labels.length===2&&!i.labels.length,"both ways");
    x.remove();ok(l.control===i&&i.labels[0]===l,"removal");
    "###,
    );
}

#[test]
fn command_discovery_matches_the_editor_without_authorizing_clipboard_writes() {
    check(
        r###"
    for(const cmd of ["insertText","delete","forwardDelete","selectAll","insertParagraph","copy"])
        ok(d.queryCommandSupported(cmd.toUpperCase()),cmd);
    ok(!d.queryCommandSupported("bold")&&!d.execCommand("copy"),"no activation");
    "###,
    );
}

#[test]
fn template_contents_share_an_inert_owner_and_change_owner_on_insertion() {
    check(
        r###"
        m.innerHTML='<template><span id=x>hi</span><template><b></b></template></template><template></template>';
        const t=m.firstChild, c=t.content, x=c.firstChild, attr=x.attributes[0], owner=c.ownerDocument;
        ok(owner!==d && owner.nodeType===9 && !owner.documentElement,"inert");
        ok(t.ownerDocument===d && owner===m.lastChild.content.ownerDocument,"shared");
        ok(owner===x.ownerDocument && owner===attr.ownerDocument && owner===x.firstChild.ownerDocument,"subtree");
        ok(owner===c.lastChild.content.firstChild.ownerDocument,"nested");
        ok(d.createDocumentFragment().ownerDocument===d,"plain fragment");
        m.appendChild(x);
        ok(x.ownerDocument===d && attr.ownerDocument===d && x.isConnected,"adoption");
        c.appendChild(x);
        ok(x.ownerDocument===owner && !x.isConnected,"return");
    "###,
    );
}

#[test]
fn foreign_batches_reject_bad_document_order_before_adopting_anything() {
    check(
        r###"
        const source=d.implementation.createHTMLDocument(),target=d.implementation.createHTMLDocument();
        const root=source.documentElement,dt=source.doctype,comment=source.createComment("stay");
        source.insertBefore(comment,root);
        const observer=new MutationObserver(()=>{});
        observer.observe(source,{childList:true});
        observer.observe(target,{childList:true});
        for(const attempt of [
            ()=>target.append(comment,root),
            ()=>target.prepend(dt,comment),
            ()=>target.doctype.before(comment,root),
            ()=>target.documentElement.after(comment,dt),
            ()=>target.doctype.replaceWith(comment,root),
            ()=>target.replaceChildren(root,comment,dt),
            ()=>target.replaceChildren(dt,comment,root),
            ()=>source.replaceChildren(dt,root),
            ()=>target.replaceChildren(comment,"text")
        ]){
            throws("HierarchyRequestError",attempt);
            ok(source.documentElement===root&&source.doctype===dt&&comment.parentNode===source,"source");
            ok(root.ownerDocument===source&&dt.ownerDocument===source&&comment.ownerDocument===source,"owner");
            ok(observer.takeRecords().length===0,"records");
        }
        target.replaceChildren(root,comment,root);
        ok(source.firstChild===dt&&target.documentElement===root&&comment.nextSibling===root,"last occurrence");
        target.prepend(dt);
        ok(!source.firstChild&&target.doctype===dt&&dt.nextSibling===comment,"single doctype");
        ok(root.ownerDocument===target&&comment.ownerDocument===target&&dt.ownerDocument===target,"moved");
    "###,
    );
}

#[test]
fn foreign_batches_preflight_fragment_children_local_cycles_and_unparented_receivers() {
    check(
        r###"
        const src=d.implementation.createHTMLDocument(),frag=src.createDocumentFragment();
        const one=src.createElement("i"),two=src.createElement("b"),loose=d.createElement("em");
        frag.append(one,two);
        const observer=new MutationObserver(()=>{});
        observer.observe(frag,{childList:true});
        throws("HierarchyRequestError",()=>d.replaceChildren(frag));
        throws("HierarchyRequestError",()=>a.append(one,m));
        throws("HierarchyRequestError",()=>m.prepend(two,src));
        throws("HierarchyRequestError",()=>m.replaceChildren(frag,src.doctype));
        ok(frag.firstChild===one&&frag.lastChild===two&&frag.childNodes.length===2,"fragment unchanged");
        let strings=0;
        for(const method of ["before","after","replaceWith"])
            loose[method](frag,{toString(){++strings;return "x"}});
        ok(strings===3&&one.ownerDocument===src&&two.parentNode===frag,"detached");
        ok(observer.takeRecords().length===0,"no speculative mutation");
        a.replaceWith(frag,one,frag);
        ok(one.ownerDocument===d&&two.ownerDocument===d&&!frag.firstChild&&frag.ownerDocument===src,"ownership");
        ok(m.firstChild===two&&two.nextSibling===one&&one.nextSibling===b,"last argument wins");
    "###,
    );
}

#[test]
fn foreign_batches_use_the_final_parent_after_conversion_and_distinguish_arenas() {
    check(
        r###"
        const left=d.implementation.createHTMLDocument(),right=d.implementation.createHTMLDocument();
        const x=left.createElement("em"),y=right.createElement("i");
        left.body.append(x);right.body.append(y);
        const marker={toString(){a.remove();return "text"}};
        a.before(x,marker,y);
        ok(!a.parentNode&&x.parentNode===left.body&&y.parentNode===right.body,"became detached");
        const other=d.implementation.createDocument(null,"");
        throws("HierarchyRequestError",()=>other.append(x,y));
        ok(x.ownerDocument===left&&y.ownerDocument===right&&!other.firstChild,"distinct IDs");
        m.append(x,y,x);
        ok(x.ownerDocument===d&&y.ownerDocument===d&&m.lastChild===x&&x.previousSibling===y,"success");
    "###,
    );
}

#[test]
fn foreign_batches_check_depth_before_draining_a_fragment() {
    check(
        r###"
        const src=d.implementation.createHTMLDocument(),frag=src.createDocumentFragment();
        const head=src.createComment("ok"),inner=src.createElement("i");
        inner.append("too deep");
        frag.append(head,inner);
        const outer=d.createElement("div");
        outer.innerHTML="<div>".repeat(511);
        let at=outer;
        for(let i=0;i<511;i++)at=at.firstChild;
        throws("HierarchyRequestError",()=>at.append(frag));
        ok(!at.firstChild&&frag.firstChild===head&&frag.lastChild===inner,"no partial detach");
        ok(head.ownerDocument===src&&inner.ownerDocument===src,"ownership");
        at.parentElement.append(frag);
        ok(at.nextSibling===head&&head.nextSibling===inner&&inner.firstChild.ownerDocument===d,"exact limit");
    "###,
    );
}

#[test]
fn attribute_copies_keep_names_values_and_the_destination_document() {
    check(
        r###"
        const x=d.implementation.createDocument("urn:root","root");
        const e=x.documentElement;
        e.setAttributeNS("urn:a","å:Key","first");
        const src=e.getAttributeNodeNS("urn:a","Key");
        const imported=d.importNode(src,true), cloned=src.cloneNode();
        ok(imported!==src&&cloned!==src&&imported!==cloned,"new wrappers");
        ok(imported.ownerDocument===d&&cloned.ownerDocument===x,"document");
        for(const v of [imported,cloned]){
            ok(v instanceof Attr && v.ownerElement===null && v.parentNode===null,"detached");
            ok(v.namespaceURI==="urn:a"&&v.localName==="Key"&&v.prefix==="å"&&v.name==="å:Key","name");
            ok(v.value==="first"&&v.nodeValue==="first"&&v.textContent==="first","value");
        }
        imported.value="copy";
        e.removeAttributeNS("urn:a","Key");
        ok(src.value==="first"&&cloned.value==="first","independent");
        const fromRemoved=d.importNode(src);
        ok(fromRemoved.value==="first"&&fromRemoved.prefix==="å","removed source");
        throws("NotSupportedError",()=>a.setAttributeNodeNS(imported));
        ok(imported.ownerElement===null&&imported.value==="copy","attachment guard");
    "###,
    );
}

#[test]
fn namespace_attributes_keep_their_owner_base_and_qualified_name() {
    check(
        r###"
        const x=d.implementation.createHTMLDocument();
        const base=x.createElement("base");
        base.setAttribute("href","https://example.test/");x.head.appendChild(base);
        const src=x.createAttributeNS("urn:alpha","å:Key");
        src.value="before";
        const copy=src.cloneNode();
        src.value="after";
        ok(copy.name==="å:Key"&&copy.localName==="Key"&&copy.prefix==="å","qualified name");
        ok(copy.value==="before"&&copy.namespaceURI==="urn:alpha","detached value");
        ok(copy.baseURI==="https://example.test/"&&d.importNode(copy).baseURI===d.baseURI,"owner base");
        ok(base.getAttributeNode("href").baseURI===copy.baseURI,"attached base");
        ok(x.createAttributeNS(null,"MiXeD").name==="MiXeD","preserve case");
        throws("NotSupportedError",()=>a.setAttributeNodeNS(copy));
        throws("NamespaceError",()=>d.createAttributeNS(null,"p:k"));
        throws("NamespaceError",()=>d.createAttributeNS("urn:x","xml:k"));
        throws("InvalidCharacterError",()=>d.createAttributeNS("x","a b"));
        throws("QuotaExceededError",()=>d.createAttributeNS("a".repeat(4097),"x"));
        throws("TypeError",()=>d.createAttributeNS("x"));
        const div=d.createElementNS("http://www.w3.org/1999/xhtml","p:div");
        ok(div instanceof HTMLDivElement&&div.cloneNode() instanceof HTMLDivElement,"interface");
        ok(div.prefix==="p"&&div.localName==="div","element name");
    "###,
    );
}

#[test]
fn attribute_copies_use_private_state_and_keep_the_plain_name() {
    check(
        r###"
        const x=d.implementation.createHTMLDocument();
        const src=x.createAttribute("P:KEY");
        src.value="before";
        customElements.define("x-attr-test",class extends HTMLElement {});
        for(const name of ["name","prefix","value","namespaceURI","ownerDocument"])
            Object.defineProperty(src,name,{get(){throw Error(name)}});
        const copy=Node.prototype.cloneNode.call(src,true);
        const imported=d.importNode(copy);
        ok(copy.name==="p:key"&&copy.localName==="p:key"&&copy.prefix===null&&copy.namespaceURI===null,"literal colon");
        ok(copy.ownerDocument===x&&imported.ownerDocument===d,"owner");
        ok(a.setAttributeNode(imported)===null&&imported.ownerElement===a,"attach");
        imported.value="after";
        ok(a.getAttribute("p:key")==="after"&&copy.value==="before","independent");
        throws("TypeError",()=>d.importNode(Object.create(Attr.prototype)));
    "###,
    );
}

#[test]
fn character_data_split_and_join_surrogate_pairs() {
    check(
        r###"
    function testNode(create, type) {
      let node = create();
      ok(node.data === "test", type + " initial");
      node.data = "🌠 test 🌠 TEST";
      ok(node.substringData(1, 8) === "\uDF20 test \uD83C", type + " substringData");
      node = create();
      node.data = "🌠 test 🌠 TEST";
      node.replaceData(1, 4, "--");
      ok(node.data === "\uD83C--st 🌠 TEST", type + " replace1");
      node.replaceData(1, 2, "\uDF1F ");
      ok(node.data === "🌟 st 🌠 TEST", type + " replace2");
      node.replaceData(5, 2, "---");
      ok(node.data === "🌟 st---\uDF20 TEST", type + " replace3");
      node.replaceData(6, 2, " \uD83D");
      ok(node.data === "🌟 st- 🜠 TEST", type + " replace4");
      node = create();
      node.data = "🌠 test 🌠 TEST";
      node.deleteData(1, 4);
      ok(node.data === "\uD83Cst 🌠 TEST", type + " delete1");
      node.deleteData(1, 4);
      ok(node.data === "🌠 TEST", type + " delete2");
      node = create();
      node.data = "🌠 test 🌠 TEST";
      node.insertData(1, "--");
      ok(node.data === "\uD83C--\uDF20 test 🌠 TEST", type + " insert1");
      node.insertData(1, "\uDF1F ");
      ok(node.data === "🌟 --\uDF20 test 🌠 TEST", type + " insert2");
      node.insertData(5, " \uD83D");
      ok(node.data === "🌟 -- 🜠 test 🌠 TEST", type + " insert3");
    }
    testNode(function() { return d.createTextNode("test") }, "Text");
    testNode(function() { return d.createComment("test") }, "Comment");
    const t = d.createTextNode("🌠");
    ok(t.data === "🌠" && t.length === 2, "length");
    const holder = d.createElement("i");
    holder.append(t);
    const half = t.splitText(1);
    ok(t.data === "\uD83C" && half.data === "\uDF20", "split");
    ok(t.wholeText === "🌠" && half.wholeText === "🌠", "wholeText rejoin");
    const joined = d.createElement("i");
    joined.append(d.createTextNode("\uD83C"), d.createTextNode("\uDF20"));
    ok(joined.textContent === "🌠" && joined.textContent.length === 2, "textContent joins halves");
    joined.normalize();
    ok(joined.childNodes.length === 1 && joined.firstChild.data === "🌠", "normalize joins halves");
    const clone = half.cloneNode();
    ok(clone.data === "\uDF20", "clone keeps lone surrogate");
    const other = new DOMParser().parseFromString("<p></p>", "text/html");
    const adopted = other.adoptNode(clone);
    ok(adopted.ownerDocument === other && adopted.data === "\uDF20", "adopt keeps lone surrogate");
    const imported = d.importNode(adopted, false);
    ok(imported.data === "\uDF20" && imported.ownerDocument === d, "import keeps lone surrogate");
    ok(d.createTextNode("\uD800").isEqualNode(d.createTextNode("\uD800")), "equal");
    ok(!d.createTextNode("\uD800").isEqualNode(d.createTextNode("\uD801")), "different lone surrogates unequal");
    const utf8 = d.createTextNode("\uD83C\uD83C");
    ok(utf8.data === "\uD83C\uD83C", "two high surrogates");
    utf8.data = "�";
    ok(utf8.data.length === 1 && utf8.data === "�", "replacement character replaces side text");
    const el = d.createElement("i");
    el.textContent = "\ud800";
    ok(el.textContent === "\ud800" && el.firstChild.data === "\ud800", "textContent setter");
    ok(new Comment("\udfff").data === "\udfff" && new Text("\ud83c").data === "\ud83c", "constructors");
    const xml = new DOMParser().parseFromString("<r/>", "application/xml");
    const pi = xml.createProcessingInstruction("t", "\ud800");
    ok(pi.data === "\ud800" && pi.length === 1, "PI data");
    pi.insertData(1, "\udc00");
    ok(pi.data === "\ud800\udc00" && pi.data.codePointAt(0) === 0x10000, "PI pairs");
    pi.textContent = "\udfff";
    ok(pi.data === "\udfff" && pi.nodeValue === "\udfff", "PI textContent");
    const cd = xml.createCDATASection("a\ud800b");
    ok(cd.data === "a\ud800b" && cd.length === 3, "CDATA");
    cd.deleteData(1, 1);
    ok(cd.data === "ab", "CDATA edit");
    const obs = d.createTextNode("\ud800");
    const mo = new MutationObserver(() => {});
    mo.observe(obs, {characterData: true, characterDataOldValue: true});
    obs.data = "\ud801";
    obs.data = "\ud801";
    const rs = mo.takeRecords();
    ok(rs.length === 2 && rs[0].oldValue === "\ud800" && rs[1].oldValue === "\ud801", "observer oldValue");
    const markup = d.createElement("i");
    markup.append(d.createTextNode("a\ud800b<&"));
    ok(markup.innerHTML === "a\ud800b&lt;&amp;" && markup.textContent === "a\ud800b<&", "innerHTML keeps lone surrogate");
    const commented = d.createElement("i");
    commented.append(d.createComment("\ud801<"));
    ok(commented.innerHTML === "<!--\ud801<-->", "comment serialization");
    const over = d.createTextNode("\ud800");
    over.appendData("yyyyyyyyyy");
    throws("QuotaExceededError", () => over.appendData("x".repeat(16777216)));
    ok(over.data === "\ud800yyyyyyyyyy" && over.length === 11, "rejected oversized edit keeps surrogates");
    function testData(create, type) {
      let n = create();
      ok(n.data === "test" && n.length === 4, type + " initial");
      n = create(); n.data = "test"; n.data = null;
      ok(n.data === "" && n.length === 0, type + " null");
      n = create(); n.data = "test"; n.data = undefined;
      ok(n.data === "undefined" && n.length === 9, type + " undefined");
      n = create(); n.data = "test"; n.data = 0;
      ok(n.data === "0" && n.length === 1, type + " zero");
      n = create(); n.data = "test"; n.data = "";
      ok(n.data === "" && n.length === 0, type + " empty");
      n = create(); n.data = "test"; n.data = "--";
      ok(n.data === "--" && n.length === 2, type + " dashes");
      n = create(); n.data = "test"; n.data = "資料";
      ok(n.data === "資料" && n.length === 2, type + " cjk");
      n = create(); n.data = "test"; n.data = "🌠 test 🌠 TEST";
      ok(n.data === "🌠 test 🌠 TEST" && n.length === 15, type + " astral");
    }
    testData(function() { return d.createTextNode("test") }, "Text");
    testData(function() { return d.createComment("test") }, "Comment");
    "###,
    );
}
