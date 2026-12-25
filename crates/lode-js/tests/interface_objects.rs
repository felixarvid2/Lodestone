//! CDATA sections, processing instructions and the interface objects over objects the engine
//! has. The expected values are Chromium's.
use lode_js::{EventLoop, Limits, LoopLimits, Value};
use std::{cell::RefCell, rc::Rc};

fn check(src: &'static str) {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(move || {
            let d = lode_html::parse_document(
                "<!doctype html><body><div id=d></div><svg id=s><![CDATA[x<y]]></svg>",
            )
            .document;
            let mut events = EventLoop::new(Limits::default(), LoopLimits::default());
            let c = events.js_mut();
            c.set_secure_context(true);
            c.attach_document(Rc::new(RefCell::new(d))).unwrap();
            let prelude = "const d=document;
                function ok(v,k){if(!v)throw Error(k)}
                function same(a,b){if(JSON.stringify(a)!==JSON.stringify(b))throw Error(JSON.stringify(a)+' is not '+JSON.stringify(b))}
                function throws(name,fn){try{fn()}catch(e){if(e.name===name)return;throw e;}throw Error('missing '+name)}
                const tag=v=>Object.prototype.toString.call(v).slice(8,-1);
                const xml=s=>new DOMParser().parseFromString(s,'application/xml');
                const write=n=>new XMLSerializer().serializeToString(n);
                const kids=n=>Array.from(n.childNodes,c=>c.nodeType+':'+c.data);";
            let code = format!(
                "{prelude}\ntry{{{src};globalThis.result='ok'}}catch(e){{globalThis.result=e.name+' '+e.message+' '+e.stack}}"
            );
            c.eval(&code).unwrap();
            assert_eq!(c.eval("result"), Ok(Value::String("ok".into())));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn the_youtube_polyfill_finds_every_character_data_interface() {
    check(
        r##"
 ["Text","Comment","CDATASection","ProcessingInstruction"].forEach(a => {
   const p = Object.create(window[a].prototype);
   ok(p instanceof CharacterData && p instanceof Node, a);
   const own = Object.getOwnPropertyDescriptor(window, a);
   ok(!own.enumerable && own.writable && own.configurable, a);

 });
 ["CDATASection","ProcessingInstruction"].forEach(a => {
   throws("TypeError", () => new window[a]());
 });
 same([Object.getPrototypeOf(CDATASection) === Text,
       Object.getPrototypeOf(ProcessingInstruction.prototype) === CharacterData.prototype],
      [true, true]);
 "##,
    );
}

#[test]
fn xml_keeps_cdata_sections_and_instructions_apart() {
    check(
        r##"
 const x = xml("<r>a<![CDATA[<b>]]>c<![CDATA[]]><?pi  d e ?></r>"), e = x.documentElement;
 same(Array.from(e.childNodes, n => [n.nodeType, n.nodeName, n.data, tag(n)]), [
   [3, "#text", "a", "Text"], [4, "#cdata-section", "<b>", "CDATASection"],
   [3, "#text", "c", "Text"], [4, "#cdata-section", "", "CDATASection"],
   [7, "pi", "d e ", "ProcessingInstruction"]]);
 same(e.lastChild.target, "pi");
 same(e.textContent, "a<b>c");
 same(write(x), "<r>a<![CDATA[<b>]]>c<![CDATA[]]><?pi d e ?></r>");
 const found = x.evaluate("//text()", x, null, 7, null);
 same(Array.from({length: found.snapshotLength}, (_, i) => found.snapshotItem(i).data),
      ["a", "<b>", "c", ""]);
 const section = e.childNodes[1];
 ok(section instanceof Text && section.wholeText === "a<b>c", "text");
 same(section.splitText(1).nodeName, "#cdata-section");
 same(kids(e), ["3:a", "4:<", "4:b>", "3:c", "4:", "7:d e "]);
 e.normalize();
 same(kids(e), ["3:a", "4:<", "4:b>", "3:c", "4:", "7:d e "]);
 ok(!x.createTextNode("a").isEqualNode(x.createCDATASection("a")), "equal");
 ok(x.createCDATASection("a").isEqualNode(x.createCDATASection("a")), "equal to its like");
 same(e.cloneNode(true).childNodes[1].nodeType, 4);
 same(x.cloneNode(true).documentElement.childNodes[1].nodeType, 4);
 same(d.importNode(e, true).childNodes[1].nodeType, 4);
 same(x.createNodeIterator(section, NodeFilter.SHOW_TEXT).nextNode(), null);
 ok(x.createNodeIterator(section, NodeFilter.SHOW_CDATA_SECTION).nextNode() === section, "show");
 const range = x.createRange();
 range.selectNodeContents(e);
 same(String(range), "a<b>c");
 const seen = [];
 const observer = new MutationObserver(() => {});
 observer.observe(section, {characterData: true});
 section.appendData("!");
 same(observer.takeRecords().map(r => r.type), ["characterData"]);
 d.body.appendChild(d.adoptNode(section));
 same([section.nodeType, section.data], [4, "<!"]);
 "##,
    );
}

#[test]
fn markers_do_not_come_from_the_document() {
    check(
        r##"
 const x = xml("<r a='&lt;![CDATA['><!--<![CDATA[--><?lode-cdata?><![CDATA[y]]></r>");
 same([x.documentElement.getAttribute("a"), kids(x.documentElement)],
      ["<![CDATA[", ["8:<![CDATA[", "7:", "4:y"]]);
 same(x.documentElement.childNodes[1].target, "lode-cdata");
 ok(xml("<r><![CDATA[a]]></s>").documentElement.localName === "parsererror", "still an error");
 "##,
    );
}

#[test]
fn processing_instruction_attributes_follow_data_and_mutate_character_data_once() {
    check(
        r##"
 const pi=d.createProcessingInstruction("t"," a='&amp;lt;'   å:c=\"&#x1F34E;\" ");
 same(pi.getAttributeNames(),["a","å:c"]);
 same(pi.getAttribute("å:c"),"🍎");
 same(pi.getAttribute("a"),"&lt;");
 const observer=new MutationObserver(()=>{});
 observer.observe(pi,{attributes:true,characterData:true,characterDataOldValue:true});
 const before=pi.data;
 pi.removeAttribute("missing");
 same(pi.toggleAttribute("a",true),true);
 same(observer.takeRecords().length,0);
 same(pi.data,before);
 pi.setAttribute("a",'?"<>&');
 same(pi.data,'a="?&quot;&lt;&gt;&amp;" å:c="🍎"');
 const records=observer.takeRecords();
 same(records.length,1);
 same(records[0].type,"characterData");
 same(records[0].oldValue,before);
 same(pi.cloneNode().getAttribute("a"),'?"<>&');
 for(const data of ["a='1'a='2'","a='1' a='2'","a='x' junk","a='&file;'","a='&#0;'","a='&#X41;'"]){
    pi.data=data;same(pi.hasAttributes(),false);same(pi.getAttributeNames(),[]);
    same(pi.toggleAttribute("a",false),false);same(pi.data,data);
 }
 pi.data='a="1"';
 pi.setAttribute({toString(){pi.data='b="2"';return "k"}},3);
 same(pi.data,'b="2" k="3"');
 throws("InvalidCharacterError",()=>pi.toggleAttribute("0"));
 throws("InvalidCharacterError",()=>pi.setAttribute("a","\ud800"));
 throws("QuotaExceededError",()=>pi.setAttribute("x","a".repeat(1048577)));
 same(pi.data,'b="2" k="3"');
 throws("TypeError",()=>pi.getAttribute.call(d.body,"a"));
 same(pi.sheet,null);
 "##,
    );
}

#[test]
fn script_makes_cdata_sections_and_instructions() {
    check(
        r##"
 const x = xml("<r/>");
 throws("NotSupportedError", () => d.createCDATASection("a"));
 throws("InvalidCharacterError", () => x.createCDATASection("a]]>"));
 throws("TypeError", () => x.createCDATASection());
 for (const [t, v] of [["a b", ""], ["1a", ""], ["a", "?>"]])
   throws("InvalidCharacterError", () => x.createProcessingInstruction(t, v));
 throws("TypeError", () => d.createProcessingInstruction("t"));
 same(x.createProcessingInstruction("a:b:c", "v").target, "a:b:c");
 const q = d.createProcessingInstruction("t", "d");
 same([q.nodeName, q.target, q.data, q.sheet, q.length, q.nodeValue, q.textContent],
      ["t", "t", "d", null, 1, "d", "d"]);
 q.appendData("e");
 q.textContent += "f";
 same(q.data + q.cloneNode().target, "deft");
 same(write(d.createProcessingInstruction("t", "")), "<?t ?>");
 const host = d.getElementById("d");
 host.append(d.createProcessingInstruction("t", "d"), "x");
 same([host.innerHTML, host.textContent], ["<?t d?>x", "x"]);
 // An HTML document writes a section it was given as text; XML keeps it.
 host.textContent = "";
 host.append(d.importNode(x.createCDATASection("a<&"), false));
 same(host.innerHTML, "a&lt;&amp;");
 same(write(host), '<div xmlns="http://www.w3.org/1999/xhtml" id="d"><![CDATA[a<&]]></div>');
 // In HTML, inline SVG included, the markup is text.
 const inline = d.getElementById("s").firstChild;
 same([inline.nodeName, inline.data], ["#text", "x<y"]);
 "##,
    );
}

#[test]
fn objects_the_engine_has_are_instances_of_their_interfaces() {
    check(
        r##"
 const chain = v => { const out = []; for (let p = Object.getPrototypeOf(v); p && p !== Object.prototype; p = Object.getPrototypeOf(p)) out.push(tag(p)); return out; };
 const illegal = names => names.forEach(n => {
   const own = Object.getOwnPropertyDescriptor(window, n);
   ok(own && !own.enumerable, n);
   throws("TypeError", () => new window[n]());
 });
 illegal(["Performance", "PerformanceTiming", "PerformanceNavigation", "StyleSheet",
   "AbstractRange", "TextTrackCue", "MathMLElement", "Permissions", "UserActivation",
   "Clipboard", "Scheduler"]);
 same(chain(performance), ["Performance", "EventTarget"]);
 ok(Object.getPrototypeOf(Performance) === EventTarget, "constructor chain");
 same(Object.keys(performance), []);
 ok(performance.now() >= 0 && performance.timeOrigin >= 0, "clock");
 same([tag(performance.timing), tag(performance.navigation), String(performance.timing)],
      ["PerformanceTiming", "PerformanceNavigation", "[object PerformanceTiming]"]);
 ok(performance.timing instanceof PerformanceTiming, "timing");
 ok(performance.navigation instanceof PerformanceNavigation, "navigation");
 same([performance.navigation.type, PerformanceNavigation.TYPE_RESERVED], [0, 255]);
 same(performance.navigation.toJSON(), {type: 0, redirectCount: 0});
 same(Object.keys(performance.timing.toJSON()).length, 21);
 same(Object.keys(performance.toJSON()), ["timeOrigin", "timing", "navigation"]);
 throws("TypeError", () => PerformanceTiming.prototype.navigationStart);
 performance.mark("m");
 same(performance.getEntriesByName("m").length, 1);
 let heard = 0;
 performance.addEventListener("x", () => heard++);
 performance.dispatchEvent(new Event("x"));
 same(heard, 1);

 d.head.innerHTML = "<style>p{}</style>";
 const sheet = d.styleSheets[0];
 same(chain(sheet), ["CSSStyleSheet", "StyleSheet"]);
 same([sheet.type, sheet.disabled, sheet.ownerNode.localName], ["text/css", false, "style"]);
 same(chain(new CSSStyleSheet()), ["CSSStyleSheet", "StyleSheet"]);

 const range = d.createRange();
 const fixed = new StaticRange({startContainer: d.body, startOffset: 0, endContainer: d.body, endOffset: 1});
 same([chain(range), chain(new Range()), chain(fixed)],
      [["Range", "AbstractRange"], ["Range", "AbstractRange"], ["StaticRange", "AbstractRange"]]);
 same([fixed.endOffset, fixed.collapsed, range.collapsed, fixed.startContainer === d.body],
      [1, false, true, true]);

 const cue = new VTTCue(1, 2, "t");
 same(chain(cue), ["VTTCue", "TextTrackCue", "EventTarget"]);
 same([cue.startTime, cue.endTime, cue.id, cue.track, cue.text], [1, 2, "", null, "t"]);

 const math = d.createElementNS("http://www.w3.org/1998/Math/MathML", "mi");
 same(chain(math), ["MathMLElement", "Element", "Node", "EventTarget"]);
 math.dataset.a = "1";
 math.style.color = "red";
 same([math.getAttribute("data-a"), math.getAttribute("style"), typeof math.focus, math.onclick,
       math.tabIndex], ["1", "color: red;", "function", null, -1]);

 same([tag(navigator.permissions), tag(navigator.userActivation), tag(scheduler)],
      ["Permissions", "UserActivation", "Scheduler"]);
 ok(navigator.permissions instanceof Permissions, "permissions");
 ok(navigator.userActivation instanceof UserActivation, "activation");
 ok(navigator.clipboard instanceof Clipboard && navigator.clipboard instanceof EventTarget, "clipboard");
 ok(scheduler instanceof Scheduler, "scheduler");
 same([navigator.userActivation.isActive, typeof scheduler.postTask, typeof scheduler.yield,
       typeof navigator.permissions.query], [false, "function", "function", "function"]);

 ok(WebKitCSSMatrix === DOMMatrix, "alias");

 for (const name of ["onstorage", "onpointercancel", "onlanguagechange", "onmessageerror"])
   ok(name in window && window[name] === null, name);
 const got = [];
 window.onstorage = e => got.push(e.type);
 dispatchEvent(new StorageEvent("storage"));
 d.body.setAttribute("onlanguagechange", "window.heard = event.type");
 dispatchEvent(new Event("languagechange"));
 same([got, window.heard], [["storage"], "languagechange"]);
 for (const name of ["error", "scroll", "online", "offline", "afterprint", "unhandledrejection"]) {
   const heard = () => {};
   d.body["on" + name] = heard;
   ok(window["on" + name] === heard, "the body's " + name);
   d.body["on" + name] = null;
 }
 "##,
    );
}
