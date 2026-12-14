use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};
fn check(src: &'static str) {
    std::thread::Builder::new().stack_size(128<<20).spawn(move||{
        let d=lode_html::parse_document("<!doctype html><body><main><p id=a>one</p><p id=b>two</p></main>").document;
        let mut c=JsContext::new(Limits::default());
        c.attach_document(Rc::new(RefCell::new(d))).unwrap();
        let prelude="const d=document, m=d.querySelector('main'),a=m.firstChild,b=m.lastChild; function ok(v,k){if(!v)throw Error(k)} function throws(name,fn){try{fn()}catch(e){if(e.name===name)return;throw e;}throw Error('missing '+name)}";
        assert_eq!(c.eval(&format!("{prelude}\n{src}\ntrue")),Ok(Value::Bool(true)));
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
    let it=d.createNodeIterator(m,1,n=>n===m?3:1);
    ok(it.nextNode()===a,"first");
    a.remove();ok(it.referenceNode===m && it.nextNode()===b,"removed after");
    it.previousNode();b.remove();ok(it.referenceNode===m && !it.pointerBeforeReferenceNode,"removed before");
    let bad=d.createNodeIterator(m,1,()=>bad.nextNode());
    throws("InvalidStateError",()=>bad.nextNode());
    m.append(b);let err=d.createTreeWalker(m,1,()=>{throw RangeError('x')});
    throws("RangeError",()=>err.nextNode());"###,
    );
}
