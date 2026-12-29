//! Exercise the page bindings with short, reproducible sequences of DOM operations.
//! Bytes select complete statements. No input text is evaluated as JavaScript.

use std::{cell::RefCell, collections::HashSet, fmt::Write, rc::Rc};

mod batch;
mod byte_stream;
mod form;
mod pattern;

use lode_dom::Document;
use lode_js::{EventLoop, Limits, LoopLimits, Value};

const STEPS: usize = 24;
const SOURCE_BYTES: usize = 4096;

// The first and last bytes also select bounded checks on either side of
// the DOM sequence. A one-byte input exercises the same binding twice,
// across a microtask checkpoint. Only numeric literals vary in the source.
const PROBES: &[&str] = &[
    r#"
        const t=new DataTransfer(), list=t.items;
        const a=list.add(String(n),"text/plain"), b=list.add(String(m),"text/html");
        list.remove(n&1);
        const first=(n&1)?a:b;
        if(list.length!==1||list[0]!==first)return false;
        list.clear();
        return !t.types.length&&!list.length&&list.add("new",first.type)!==first;
    "#,
    r#"
        const t=new Touch({target:box,identifier:n,clientX:m});
        const e=new TouchEvent("touchstart",{touches:[t],changedTouches:[t]});
        return !e.isTrusted&&e.touches.item(0)===t&&e.changedTouches.item(0).target===box
            &&e.changedTouches[0].clientX===m&&e.touches.item(1)===null;
    "#,
    r#"
        const a=new DOMMatrix([1,0,0,1,n,m]),p=a.transformPoint({x:m,y:n});
        a.e=-1;
        return p.x===n+m&&p.y===n+m&&a.transformPoint().x===-1;
    "#,
    r#"
        const mode=(n&1)?"manual":"auto";
        box.popover=mode;
        box.showPopover();
        const open=box.matches(":popover-open");
        box.hidePopover();
        box.popover=null;
        return open&&!box.matches(":popover-open")&&!box.hasAttribute("popover");
    "#,
    r#"
        const r=document.createRange(),start=box.childNodes.length;
        r.selectNodeContents(box);
        const temp=document.createElement("i");
        box.insertBefore(temp,box.firstChild);
        const end=r.endOffset;
        box.removeChild(temp);
        return r.startContainer===box&&r.endContainer===box&&r.endOffset===start
            &&end===(start?start+1:0);
    "#,
    r#"
        const mode=(n&1)?"true":"plaintext-only";
        box.contentEditable=mode;
        const editable=box.isContentEditable&&box.contentEditable===mode;
        box.contentEditable="inherit";
        return editable&&!box.isContentEditable&&!box.hasAttribute("contenteditable");
    "#,
    r#"
        const name="probe"+n;
        performance.mark(name,{startTime:m});
        const entries=performance.getEntriesByName(name,"mark");
        performance.clearMarks(name);
        return entries.length===1&&entries[0].startTime===m
            &&performance.getEntriesByName(name,"mark").length===0;
    "#,
    r#"
        const image=new ImageData(n+1,m+1);
        const last=image.width*image.height*4-1;
        image.data[last]=n+m;
        return image.data.length===4*(n+1)*(m+1)&&image.data[last]===n+m;
    "#,
    r#"
        const fragment=document.createDocumentFragment(), a=document.createElement("i");
        a.setAttribute("data-probe",String(n));
        a.append(String(m));
        const b=a.cloneNode(true);
        fragment.append(a,b);
        if(!a.isEqualNode(b)||a.getRootNode()!==fragment||a.compareDocumentPosition(b)!==4)
            return false;
        b.firstChild.appendData("!");
        return !a.isEqualNode(b)&&b.compareDocumentPosition(a)===2;
    "#,
    r#"
        const wrapper=document.createElement("span"), t=document.createTextNode("🥭"+m);
        wrapper.appendChild(t);
        const r=document.createRange(), end=t.length;
        r.setStart(t,1);
        r.setEnd(t,end);
        const tail=t.splitText(2);
        t.insertData(0,String(n));
        return r.startContainer===t&&r.startOffset===1+String(n).length
            &&r.endContainer===tail&&r.endOffset===end-2&&tail.wholeText===n+"🥭"+m;
    "#,
    r#"
        const f=document.createElement("form");
        f.innerHTML='<input name=g type=radio value=a><input name=g type=radio value=b>';
        const list=f.elements.namedItem("g"), k=(n+m)&1;
        list.value=k?"b":"a";
        if(list.length!==2||!list[k].checked||list[1-k].checked)return false;
        const chosen=list[k];
        list[1-k].remove();
        return list.length===1&&f.g===chosen&&list.value===chosen.value;
    "#,
    r#"
        const f=document.createElement("form");
        f.innerHTML='<select name=pet><option>A</option></select>';
        const select=f.pet, choices=select.options, k=(n+m)%4;
        const option=new Option(String(n),String(m));
        choices[k]=option;
        choices.selectedIndex=k;
        if(select.item(k)!==option||select.value!==String(m))return false;
        select.remove(k);
        return f.elements[0]===select&&choices.length===k&&option.parentNode===null;
    "#,
    r#"
        const doc=new DOMParser().parseFromString("<main></main>","text/html");
        const root=document.createElement("section");
        root.innerHTML="<p><b></b></p><p><b></b></p>";
        const all=root.querySelectorAll("p,b"), k=(n+m)&1;
        const chosen=root.children[k], live=root.getElementsByTagName("b");
        doc.adoptNode(chosen);
        if(live.length!==1||all.length!==4||all[2*k]!==chosen
            ||all[2*k+1]!==chosen.firstChild)return false;
        document.adoptNode(chosen);
        root.prepend(chosen);
        return live.length===2&&live[0]===all[2*k+1]&&all.item(2*k)===chosen;
    "#,
    r#"
        const doc=new DOMParser().parseFromString("<main></main>","text/html");
        const f=document.createElement("form");
        f.innerHTML="<select name=x><option>A</option></select>";
        const controls=f.elements, list=controls.x.options;
        doc.adoptNode(f);
        const first=list[0];
        first.textContent=String(n);
        document.adoptNode(f);
        list.add(new Option(String(m)));
        return controls.namedItem("x")===f.firstChild&&list[0]===first
            &&list.length===2&&list[0].textContent===String(n)&&list[1].text===String(m);
    "#,
    r#"
        const doc=new DOMParser().parseFromString("<main></main>","text/html");
        const root=document.createElement("div"),child=document.createElement("i");
        root.appendChild(child);
        child.id=String(n);
        const mo=new MutationObserver(()=>{});
        mo.observe(root,{childList:true,subtree:true,attributes:true});
        mo.observe(child,{attributeOldValue:true});
        doc.adoptNode(child);
        child.id="id"+m;
        const rs=mo.takeRecords();
        mo.disconnect();
        return rs.length===2&&rs[0].target===root&&rs[0].removedNodes[0]===child
            &&rs[1].target===child&&rs[1].oldValue===String(n);
    "#,
    r#"
        const doc=new DOMParser().parseFromString("<main></main>","text/html");
        const root=document.createElement("div");
        root.innerHTML="<b>one</b><i>two</i>";
        const elem=root.children[(n+m)&1], t=elem.firstChild, old=t.data;
        const mo=new MutationObserver(()=>{});
        mo.observe(root,{subtree:true,characterDataOldValue:true});
        doc.adoptNode(elem);
        t.appendData(String(n));
        document.adoptNode(t);
        t.data=String(m);
        const rs=mo.takeRecords();
        mo.disconnect();
        return rs.length===2&&rs[0].target===t&&rs[1].target===t
            &&rs[0].oldValue===old&&rs[1].oldValue===old+n;
    "#,
    r#"
        const e=document.createElement("b"), map=e.attributes, name="data-k"+n;
        e.id="i"+n;
        e.setAttribute(name,String(n));
        e.setAttribute("length",String(m));
        const first=map[name], it=map[Symbol.iterator]();
        if(it.next().value!==map.id || Object.keys(map).join()!=="0,1,2")return false;
        e.setAttribute(name,String(m));
        e.removeAttribute(name);
        e.setAttribute(name,"new");
        const desc=Object.getOwnPropertyDescriptor(map,name);
        return first.ownerElement===null && first.value===String(m)
            && desc.value===map[2] && !desc.enumerable && !desc.writable
            && desc.value!==first && it.next().value===e.getAttributeNode("length")
            && map.length===3 && !Object.hasOwn(map,"length");
    "#,
    r#"
        const other=document.implementation.createHTMLDocument();
        const e=document.createElement("p");
        e.id="a"+n;
        e.title="b"+m;
        const id=e.attributes.id, title=e.attributes.title;
        e.setAttribute("id",{toString(){other.adoptNode(e);return "v"+m}});
        if(id.value!=="v"+m || id.compareDocumentPosition(title)!==36)return false;
        e.removeAttribute("id");
        document.adoptNode(e);
        e.id="a"+n;
        const pos=id.compareDocumentPosition(title);
        return (pos===35||pos===37)&&id.ownerDocument===other&&title.ownerDocument===document
            && id!==e.attributes.id && id.getRootNode()===id && !e.contains(id);
    "#,
    r#"
        const xml=new DOMParser().parseFromString('<r xmlns:p="urn:p"><p:k p:id="x"/><k/></r>',"application/xml");
        const list=xml.getElementsByTagNameNS("urn:p","k");
        const e=list[0], attr=e.getAttributeNodeNS("urn:p","id");
        if(attr!==e.attributes["p:id"]||attr.namespaceURI!=="urn:p")return false;
        const copy=xml.createElementNS("urn:p","q:k");
        copy.setAttribute("id","name"+n);
        if(m&1) e.before(copy); else e.after(copy);
        e.removeAttribute("p:id");
        return list.length===2 && list.item(m&1)===e && attr.ownerElement===null
            && attr.value==="x" && attr.namespaceURI==="urn:p" && !e.hasAttributes();
    "#,
    r#"
        const e=document.createElement("i");
        e.className="first a"+n+" a"+n+" end";
        const t=e.classList, it=t.entries();
        if(t.length!==3||it.next().value[1]!=="first")return false;
        const retained=e.attributes.class;
        t.remove("first");
        t.replace("end","z"+m);
        const next=it.next().value;
        e.removeAttribute("class");
        t.add("fresh");
        return next[0]===1 && next[1]==="z"+m && it.next().done
            && t[0]==="fresh" && retained.value==="a"+n+" z"+m
            && retained.ownerElement===null && retained!==e.attributes.class;
    "#,
    r#"
        const doc=document.implementation.createHTMLDocument();
        const p=document.createElement("p"), a=document.createElement("i");
        p.append(a);
        const arg=(to,s)=>({toString(){to.adoptNode(p);return s}});
        p.insertAdjacentHTML(arg(doc,"beforeend"),"<b>"+n+"</b>");
        const b=p.lastChild;
        if(b===a||b.ownerDocument!==doc||b.textContent!==String(n))return false;
        p.replaceChildren(b,arg(document,String(m)),a);
        return p.firstChild===b&&p.lastChild===a&&a.ownerDocument===document
            &&b.nextSibling.data===String(m)&&p.childNodes.length===3;
    "#,
    r#"
        const doc=document.implementation.createHTMLDocument();
        const p=document.createElement("p"), f=document.createDocumentFragment();
        const text=document.createTextNode(String(n));
        f.append(text);
        p.append(String(m));
        p.replaceChildren(f,{toString(){doc.adoptNode(p);return "x"}});
        return p.textContent===n+"x"&&p.ownerDocument===doc&&f.firstChild===null
            &&p.firstChild===text&&text.ownerDocument===doc&&f.ownerDocument===document;
    "#,
    r#"
        const doc=document.implementation.createHTMLDocument();
        const p=document.createElement("div");
        p.innerHTML="<b>"+n+"</b><i>"+m+"</i>";
        const it=document.createNodeIterator(p,1);
        const a=p.firstChild,b=p.lastChild;
        if(it.nextNode()!==p||it.nextNode()!==a)return false;
        if((n+m)&1)it.previousNode();
        doc.adoptNode(p);
        if(it.referenceNode!==a)return false;
        a.remove();
        document.adoptNode(p);
        return it.nextNode()===b&&it.previousNode()===b&&it.pointerBeforeReferenceNode;
    "#,
    r#"
        const doc=document.implementation.createHTMLDocument();
        const p=document.createElement("p"), t=document.createTextNode(String(m));
        p.append(t);
        const it=document.createNodeIterator(p,4,node=>{
            if(node===t)doc.adoptNode(p);
            return node===t?NodeFilter.FILTER_ACCEPT:NodeFilter.FILTER_SKIP;
        });
        if(it.nextNode()!==t||it.referenceNode!==t||t.ownerDocument!==doc)return false;
        t.replaceWith(String(n));
        return it.referenceNode===p&&it.nextNode()===null;
    "#,
    r#"
        const doc=new DOMParser().parseFromString('<r xmlns:p="u" p:Key="A" p:key="B"/>',"application/xml");
        const e=doc.documentElement;
        const upper=e.attributes["p:Key"],lower=e.attributes["p:key"];
        e.setAttribute("p:key",String(m));
        if(upper.value!=="A"||lower.value!==String(m)||e.attributes.length!==3)return false;
        if(upper.compareDocumentPosition(lower)!==36||lower.compareDocumentPosition(upper)!==34)return false;
        document.adoptNode(e);
        if(n&1)e.removeAttributeNS("u","key");
        else if(e.attributes.removeNamedItemNS("u","key")!==lower)return false;
        return lower.ownerElement===null&&lower.value===String(m)
            &&upper.ownerElement===e&&upper.ownerDocument===document&&e.attributes.length===2;
    "#,
    r#"
        const p=document.createElement("p"),key="data-item"+n;
        p.setAttribute(key,"a");
        const map=p.attributes,old=map[key];
        if(map.removeNamedItem(key)!==old)return false;
        p.setAttribute(key,String(m));
        let code="";
        try{p.removeAttributeNode(old)}catch(e){code=e.name}
        const live=map[key];
        return code==="NotFoundError"&&live!==old&&old.ownerElement===null
            &&p.removeAttributeNode(live)===live&&live.value===String(m)&&!map.length;
    "#,
    r#"
        const x=document.createElementNS("http://www.w3.org/2000/svg","svg");
        x.setAttribute("viewBox",String(n));
        x.setAttribute("viewbox",String(m));
        const copy=x.cloneNode(false);
        if(copy.attributes.length!==2||!x.isEqualNode(copy))return false;
        const key=(n&1)?"viewBox":"viewbox";
        const attr=copy.attributes[key];
        copy.toggleAttribute(key);
        return copy.attributes.length===1 && !x.isEqualNode(copy)
            && attr.value===String((n&1)?n:m)&&attr.ownerElement===null;
    "#,
    r#"
        const e=document.createElement("p"),f=document.createDocumentFragment(),b=document.createTextNode(String(n));
        e.id=String(m);
        const attr=e.attributes.id;
        f.append(b);
        if(n&1)e.removeAttributeNode(attr);
        let first="",second="";
        try{e.appendChild(attr)}catch(err){first=err.name}
        try{e.insertBefore(f,attr)}catch(err){second=err.name}
        return first==="HierarchyRequestError"&&second==="NotFoundError"&&
            !e.hasChildNodes()&&f.firstChild===b&&attr.value===String(m);
    "#,
    r#"
        const s=document.createElement("select"),g=document.createElement("optgroup");
        g.append(" ",new Option("first"));s.appendChild(g);
        const size=16382-(n%4),l=s.options;
        l.length=size;
        const last=new Option("last",String(m));
        l[size-1]=last;s.selectedIndex=size-1;
        let error="";
        try{l[16382+n]=new Option("hidden")}catch(e){error=e.name}
        if(error!=="QuotaExceededError"||s.length!==size||s.value!==String(m))return false;
        s.add(last,0);
        return s.length===size&&l[0]===last&&last.selected&&s.selectedIndex===0;
    "#,
    r#"
        const key="event"+n,detail={value:m};
        const local=new PerformanceMark(key,{startTime:n,detail});
        if(performance.getEntriesByName(key).length)return false;
        const mark=performance.mark(key,{startTime:n,detail});
        const measure=performance.measure(key,{start:key,duration:m,detail});
        detail.value=-1;
        const list=performance.getEntriesByName(key);
        performance.clearMeasures(key);
        performance.clearMarks(key);
        return local!==mark&&local.detail.value===m&&mark.detail.value===m
            &&measure instanceof PerformanceMeasure&&measure.detail.value===m
            &&measure.startTime===n&&measure.duration===m&&list.length===2
            &&list.includes(mark)&&list.includes(measure)&&!performance.getEntriesByName(key).length;
    "#,
    r#"
        const e=document.createElement("i"),name="data-"+n;
        e.setAttribute(name,"start");
        const a=e.attributes[0], k=["value","textContent","nodeValue"][m%3];
        a[k]=n;
        if(e.attributes[0]!==a || e.getAttribute(name)!==String(n))return false;
        a[k]={toString(){
            e.removeAttributeNode(a);
            e.setAttribute(name,"replacement");
            return String(m);
        }};
        if(a.ownerElement!==null || a.value!==String(m))return false;
        a[k]=null;
        return a.textContent===(k==="value"?"null":"") && e.attributes[0]!==a &&
            e.getAttribute(name)==="replacement";
    "#,
    r#"
        const key="pulse"+n, capture=!!(m&1), old=new AbortController(), live=new AbortController();
        const signal=(m&2)?AbortSignal.any([old.signal]):old.signal;
        let calls=0;
        const hit=()=>++calls, listener=(m&4)?{handleEvent:hit}:hit;
        box.addEventListener(key,()=>{
            old.abort(n);
            box.addEventListener(key,listener,{capture,signal:live.signal,once:!!(m&8)});
        },{capture,once:true});
        box.addEventListener(key,listener,{capture,signal});
        box.dispatchEvent(new Event(key));
        if(calls!==0||signal.reason!==n)return false;
        box.dispatchEvent(new Event(key));
        live.abort(m);
        box.addEventListener(key,listener,{capture,signal});
        box.dispatchEvent(new Event(key));
        return calls===1;
    "#,
    r#"
        const impl=document.implementation, ns=(n&1)?"http://www.w3.org/2000/svg":null;
        const dt=impl.createDocumentType("R","public"+n,"urn:"+m);
        const src=impl.createDocument(ns,"R",dt), dst=src.cloneNode(true);
        if(dst.contentType!==src.contentType||dst.doctype.ownerDocument!==dst)return false;
        try{dst.insertBefore(dt,dst.documentElement);return false}
        catch(e){if(e.name!=="HierarchyRequestError")throw e}
        const copy=dst.importNode(dt,!!(m&1));
        dst.replaceChild(copy,dst.doctype);
        return copy!==dt&&copy.ownerDocument===dst&&dst.isEqualNode(src)&&src.doctype===dt
            &&new XMLSerializer().serializeToString(copy)==='<!DOCTYPE R PUBLIC "public'+n+'" "urn:'+m+'">';
    "#,
    r#"
        const parse=s=>new DOMParser().parseFromString(s,"application/xml");
        const p="p"+n,uri="urn:one"+m, attr="urn:key"+m;
        const x=parse('<r xmlns:'+p+'="'+uri+'" xmlns:q="'+attr+'"><'+p+':E q:k="v"/></r>');
        const e=x.documentElement.firstChild;
        const dst=document.implementation.createDocument("urn:other",p+":Other");
        const copy=m&1?dst.adoptNode(e):dst.importNode(e,true);
        dst.documentElement.append(copy);
        copy.setAttributeNS("urn:extra",m&2?p+":extra":"extra","x");
        const result=new XMLSerializer().serializeToString(m&4?copy:dst);
        const root=parse(result).documentElement,child=m&4?root:root.firstChild;
        return copy.namespaceURI===uri&&child.namespaceURI===uri
            &&child.getAttributeNS(attr,"k")==="v"&&child.getAttributeNS("urn:extra","extra")==="x"
            &&(m&1?copy===e:copy!==e);
    "#,
];

fn check_binding(page: &mut EventLoop, op: u8, arg: u8) {
    let index = usize::from(op) % PROBES.len();
    let src = format!(
        "((box,n,m)=>{{ {} }})(document.querySelector('main'),{},{})",
        PROBES[index],
        op >> 4,
        arg >> 4
    );
    assert!(src.len() <= SOURCE_BYTES);
    assert_eq!(
        page.run_script_now(&src).unwrap().result,
        Ok(Value::Bool(true)),
        "binding {index}, op {op}, arg {arg}"
    );
    // A popover tells of its change in a task of its own; nothing else is left to do.
    for report in page.run_until(page.now()) {
        assert!(report.result.is_ok(), "binding {index}: {report:?}");
    }
    assert_eq!(page.timer_count(), 0);
    assert_eq!(page.queued_microtasks(), 0);
    assert_eq!(page.queued_tasks(), 0);
    assert_eq!(page.js().tracked_listeners(), 0);
}

pub fn fuzz_script(data: &[u8]) {
    // The Boa parser and VM need a large native stack, including in the debug test suite.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn_scoped(scope, || run(data))
            .expect("script thread")
            .join()
            .unwrap_or_else(|e| std::panic::resume_unwind(e));
    });
}

fn run(data: &[u8]) {
    let doc = Rc::new(RefCell::new(
        lode_html::parse_document("<!doctype html><body><main></main><input><input type=checkbox>")
            .document,
    ));
    let limits = LoopLimits {
        max_timers: STEPS,
        max_tasks: STEPS,
        max_microtasks: STEPS,
        max_microtasks_per_checkpoint: STEPS,
        max_tasks_per_run: STEPS,
        ..Default::default()
    };
    let mut page = EventLoop::new(
        Limits {
            max_source_bytes: SOURCE_BYTES,
            ..Default::default()
        },
        limits,
    );
    page.js_mut().attach_document(doc.clone()).unwrap();
    if data.first().is_some_and(|b| b & 31 == 21) {
        byte_stream::check(&mut page, data);
    }
    if let Some((&first, rest)) = data.split_first()
        && first & 15 == 12
        && !rest.is_empty()
    {
        batch::check(&mut page, rest);
    }
    if data.first().is_some_and(|b| b & 31 == 18) {
        pattern::check(&mut page, data);
    } else if data.first().is_some_and(|b| b & 31 == 19) {
        pattern::paths(&mut page, data);
    }
    // Exercise body parsing on a subset of pages, preserving pages
    // without a Fetch host and the full DOM sequence on both paths.
    if data.first().is_some_and(|b| b & 15 == 14) {
        form::check(&mut page, data);
    }
    let data = &data[..data.len().min(STEPS)];
    if let (Some(&first), Some(&last)) = (data.first(), data.last()) {
        check_binding(&mut page, first, last);
    }
    let mut src = String::from(
        r#"
        (function() {
            const box = document.querySelector("main");
            const field = box.nextSibling;
            const check = field.nextSibling;
            let count = 0;
            function tick() {
                check.checked = !check.checked;
                box.setAttribute("data-ticks", ++count);
            }
            box.addEventListener("tick", tick);
    "#,
    );
    let mut timers = 0;
    let mut ticks = 0;
    for &byte in data {
        let n = byte >> 4;
        match byte & 15 {
            0 => write!(src, "box.innerHTML = '<i>{n}</i><b>two</b>';").unwrap(),
            1 => write!(src, "box.textContent = '{n}';").unwrap(),
            2 => src.push_str("box.appendChild(document.createElement('span'));"),
            3 => src.push_str("if (box.firstChild) box.removeChild(box.firstChild);"),
            4 => src.push_str("if (box.firstChild) box.appendChild(box.firstChild);"),
            5 => src.push_str("box.insertAdjacentHTML('afterbegin','<u>x</u>');"),
            6 => src.push_str("box.insertAdjacentText('beforeend','<&>');"),
            7 => src.push_str("box.innerHTML = box.innerHTML;"),
            8 => write!(src, "field.value = 'value{n}';").unwrap(),
            9 => src.push_str("field.defaultValue = box.textContent;"),
            10 => src.push_str("box.textContent = field.value;"),
            11 => {
                src.push_str("box.dispatchEvent(new Event('tick'));");
                ticks += 1;
            }
            12 => {
                write!(src, "setTimeout(tick,{n});").unwrap();
                timers += 1;
                ticks += 1;
            }
            13 => {
                src.push_str("queueMicrotask(tick);");
                ticks += 1;
            }
            14 => src.push_str("clearTimeout(setTimeout(tick, 1));"),
            _ => src.push_str("box.setAttribute('data-state', check.checked);"),
        }
    }
    src.push_str("box.removeEventListener('tick', tick); })();");
    assert!(src.len() <= SOURCE_BYTES);
    page.run_script_now(&src).unwrap().result.unwrap();
    assert_eq!(page.timer_count(), timers);
    assert!(page.timer_count() <= limits.max_timers);
    assert_eq!(page.queued_microtasks(), 0);
    let reports = page.run_until(32);
    assert_eq!(reports.len(), timers);
    for report in reports {
        report.result.unwrap();
    }
    assert_eq!(page.timer_count(), 0);
    assert_eq!(page.queued_tasks(), 0);
    assert_eq!(page.js().tracked_listeners(), 0);
    assert_eq!(
        page.js_mut()
            .eval("document.querySelector('[type=checkbox]').checked"),
        Ok(Value::Bool(ticks % 2 == 1))
    );

    assert_eq!(
        page.js_mut()
            .eval("Number(document.querySelector('main').getAttribute('data-ticks'))"),
        Ok(Value::Number(f64::from(ticks)))
    );
    if let (Some(&first), Some(&last)) = (data.first(), data.last()) {
        check_binding(&mut page, last, first);
    }
    page.js_mut().collect_garbage();
    let mut doc = doc.borrow_mut();
    doc.collect();
    assert!(doc.is_pinned(doc.root()));
    assert_eq!(check_tree(&doc), page.js().tracked_wrappers());
}

// After the IIFE and the last timer, no script refers to a node. The document stays pinned, and
// so do nodes in its tree whose wrappers were given something to keep; the number of pinned nodes
// is returned. A detached node has nothing to keep it: all live nodes must be reachable exactly
// once, and the child and sibling links must agree.
fn check_tree(doc: &Document) -> usize {
    assert!(doc.live_count() <= 8 + 4 * STEPS);
    let mut seen = HashSet::new();
    let mut pinned = 0;
    let mut stack = vec![doc.root()];
    while let Some(parent) = stack.pop() {
        assert!(seen.insert(parent));
        pinned += usize::from(doc.is_pinned(parent));
        let mut previous = None;
        for (i, child) in doc.children(parent).enumerate() {
            assert!(i < doc.live_count());
            let n = doc.node(child);
            assert_eq!(n.parent(), Some(parent));
            assert_eq!(n.prev_sibling(), previous);
            previous = Some(child);
            stack.push(child);
        }
        assert_eq!(doc.node(parent).last_child(), previous);
    }
    assert_eq!(seen.len(), doc.live_count());
    pinned
}

#[test]
fn every_binding_is_checked_before_and_after_dom_edits() {
    let count = u8::try_from(PROBES.len()).unwrap();
    for probe in 0..count {
        // Keep both ends on this probe even when the number of probes
        // does not divide 256. Exercise different high nibbles.
        let upper = probe + (u8::MAX - probe) / count * count;
        fuzz_script(&[upper, 0, 11, 12, 13, probe]);
    }
}

#[test]
fn script_sequences_finish_with_a_consistent_document() {
    fuzz_script(&[]);
    fuzz_script(&(0..16).collect::<Vec<_>>());
    fuzz_script(&[12; STEPS]);
    fuzz_script(&[13; STEPS]);
    fuzz_script(&[11; STEPS + 1]);
    fuzz_script(&[5, 6, 7, 4, 3, 11, 12, 14, 8, 10, 9]);
}
