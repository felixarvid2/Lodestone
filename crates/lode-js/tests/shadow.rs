//! Shadow trees through the bindings: roots, slots, events and custom elements.

use std::{cell::RefCell, rc::Rc};

use lode_js::{JsContext, Limits, Value};

/// Evaluates each source in one page; microtasks run after it. Each must give its string.
fn page(html: &'static str, steps: &'static [(&'static str, &'static str)]) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let doc = Rc::new(RefCell::new(lode_html::parse(html)));
            let mut c = JsContext::new(Limits::default());
            c.attach_document(doc).unwrap();
            c.eval(
                "var $=s=>document.querySelector(s);
                 var nm=n=>n===window?'window':n===document?'document':n===null?'null':
                    n.host?'#'+n.host.id:n.id||n.nodeName.toLowerCase();
                 var names=l=>Array.from(l,nm).join();
                 var error=f=>{try{f();return 'none'}catch(e){return e.name}};",
            )
            .unwrap();
            for (src, want) in steps {
                assert_eq!(c.eval(src), Ok(Value::String((*want).to_string())), "{src}");
            }
        })
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

#[test]
fn a_root_is_a_tree_of_its_own() {
    page(
        "<div id=h><b id=light>l</b></div><img id=i>",
        &[
            (
                "var h=$('#h'), r=h.attachShadow({mode:'open',delegatesFocus:true});
                 r.innerHTML='<p id=p>in</p><slot id=s></slot>';
                 [r instanceof ShadowRoot,r instanceof DocumentFragment,h.shadowRoot===r,r.host===h,r.mode,
                  r.delegatesFocus,r.slotAssignment,r.nodeType,r.nodeName,r.parentNode].join()",
                "true,true,true,true,open,true,named,11,#document-fragment,",
            ),
            (
                "[h.firstChild.id,h.childNodes.length,h.innerHTML,h.textContent,$('#p'),r.querySelector('#p').id,
                  r.getElementById('p').id,document.getElementById('p'),r.children.length,r.innerHTML,
                  document.getElementsByTagName('p').length].join('|')",
                "light|1|<b id=\"light\">l</b>|l||p|p||2|<p id=\"p\">in</p><slot id=\"s\"></slot>|0",
            ),
            (
                "var p=r.firstChild;
                 [nm(p.getRootNode()),nm(p.getRootNode({composed:true})),p.isConnected,document.contains(p),
                  p.parentNode===r,p.parentElement].join()",
                "#h,document,true,false,true,",
            ),
            (
                "[error(()=>h.attachShadow({mode:'open'})),error(()=>$('#i').attachShadow({mode:'open'})),
                  error(()=>document.createElement('p').attachShadow({})),error(()=>r.cloneNode()),
                  error(()=>document.adoptNode(r)),error(()=>new ShadowRoot())].join()",
                "NotSupportedError,NotSupportedError,TypeError,NotSupportedError,HierarchyRequestError,TypeError",
            ),
            (
                "h.innerHTML='<i>x</i>'; h.textContent=''; h.replaceChildren('a','b');
                 [h.shadowRoot===r,h.textContent,r.childNodes.length].join()",
                "true,ab,2",
            ),
            (
                "var c=document.createElement('div').attachShadow({mode:'closed'});
                 [c.host.shadowRoot,c.mode].join()",
                ",closed",
            ),
        ],
    );
}

#[test]
fn slots_take_children_by_name_and_tell_when_they_change() {
    page(
        "<div id=h><b id=a slot=x></b><i id=b></i>t</div>",
        &[
            (
                "var h=$('#h'),r=h.attachShadow({mode:'open'}),log=[];
                 r.innerHTML='<slot name=x id=x></slot><slot id=d><u id=f></u></slot>';
                 var [x,d]=r.children;
                 r.addEventListener('slotchange',e=>log.push(e.target.id+e.bubbles+e.composed));
                 [x instanceof HTMLSlotElement,x.name,names(x.assignedNodes()),names(d.assignedNodes()),
                  names(d.assignedElements()),nm($('#a').assignedSlot),nm(h.lastChild.assignedSlot),$('#a').slot].join('|')",
                "true|x|a|b,#text|b|x|d|x",
            ),
            ("log.join()", "xtruefalse,dtruefalse"),
            (
                "log.length=0; $('#a').slot=''; names(d.assignedNodes())+'|'+names(x.assignedNodes())+'|'+log",
                "a,b,#text||",
            ),
            ("log.join()", "xtruefalse,dtruefalse"),
            (
                "h.replaceChildren(); names(d.assignedNodes())+'|'+names(d.assignedNodes({flatten:true}))",
                "|f",
            ),
            (
                "var g=document.createElement('div'),m=g.attachShadow({mode:'closed',slotAssignment:'manual'});
                 m.innerHTML='<slot></slot>'; g.innerHTML='<b id=q></b><i></i>'; m.firstChild.assign(g.firstChild);
                 names(m.firstChild.assignedNodes())+nm(g.firstChild.assignedSlot)",
                "qnull",
            ),
        ],
    );
}

#[test]
fn events_leave_a_tree_only_when_composed_and_hide_what_is_inside() {
    page(
        "<main id=m><div id=h><b id=l></b></div></main>",
        &[
            (
                "var h=$('#h'),r=h.attachShadow({mode:'open'}),log=[];
                 r.innerHTML='<p id=p><slot id=s></slot></p><u id=u></u>';
                 var p=r.querySelector('#p'),hear=(t,c)=>t.addEventListener('x',e=>
                    log.push(nm(t)+(c?'!':'')+':'+nm(e.target)+e.eventPhase),c);
                 for(const t of [p,r,h,$('#m'),window]){hear(t,true);hear(t,false)}
                 p.dispatchEvent(new Event('x',{bubbles:true})); log.join()",
                "#h!:p1,p!:p2,p:p2,#h:p3",
            ),
            (
                "log.length=0; var e=new Event('x',{bubbles:true,composed:true});
                 p.dispatchEvent(e); [log.join(),nm(e.target),e.composedPath().length].join('|')",
                "window!:h1,m!:h1,h!:h2,#h!:p1,p!:p2,p:p2,#h:p3,h:h2,m:h3,window:h3|h|0",
            ),
            (
                "log.length=0; e=new Event('x',{bubbles:true}); p.dispatchEvent(e); String(e.target)",
                "null",
            ),
            // A slotted node goes through its slot, and stays the target.
            (
                "log.length=0; $('#l').dispatchEvent(new Event('x',{bubbles:true})); log.join()",
                "window!:l1,m!:l1,h!:l1,#h!:l1,p!:l1,p:l3,#h:l3,h:l3,m:l3,window:l3",
            ),
            (
                "var paths=[]; h.addEventListener('y',e=>paths.push(names(e.composedPath())));
                 p.dispatchEvent(new Event('y',{composed:true})); paths.join()",
                "p,#h,h,m,body,html,document,window",
            ),
            // The pointer moves between two nodes of the tree: nobody outside hears of it.
            (
                "log.length=0;
                 p.dispatchEvent(new MouseEvent('x',{bubbles:true,composed:true,relatedTarget:r.querySelector('#u')}));
                 log.join()",
                "#h!:p1,p!:p2,p:p2,#h:p3",
            ),
            (
                "var rel=[]; for(const t of [p,h])t.addEventListener('z',e=>rel.push(nm(e.relatedTarget)));
                 $('#m').addEventListener('z',e=>rel.push(nm(e.relatedTarget)));
                 p.dispatchEvent(new MouseEvent('z',{bubbles:true,composed:true,relatedTarget:$('#m')}));
                 $('#m').dispatchEvent(new MouseEvent('z',{relatedTarget:p})); rel.join()",
                "m,m,m,h",
            ),
        ],
    );
}

#[test]
fn a_closed_tree_is_left_out_of_the_path_outside_it() {
    page(
        "<div id=h><b id=l></b></div>",
        &[(
            "var h=$('#h'),r=h.attachShadow({mode:'closed'}),out=[];
             r.innerHTML='<p id=p><slot id=s></slot></p>';
             var p=r.firstChild;
             for(const t of [p,h])t.addEventListener('x',e=>out.push(names(e.composedPath().slice(0,4))));
             p.dispatchEvent(new Event('x',{composed:true,bubbles:true}));
             $('#l').dispatchEvent(new Event('x',{bubbles:true}));
             out.join('|')",
            "p,#h,h,body|h,body,html,document|l,s,p,#h|l,h,body,html",
        )],
    );
}

#[test]
fn custom_elements_build_and_upgrade_shadow_trees() {
    page(
        "<x-a id=one title=t><b>kid</b></x-a>",
        &[
            (
                "var log=[];
                 class B extends HTMLElement{connectedCallback(){log.push('B+'+(this.getRootNode()instanceof ShadowRoot))}
                    disconnectedCallback(){log.push('B-')}}
                 class A extends HTMLElement{
                    constructor(){super();this.attachShadow({mode:'closed'}).innerHTML='<x-b></x-b><slot></slot>';
                        this.internals=this.attachInternals()}
                    connectedCallback(){log.push('A+'+nm(this.internals.shadowRoot))}}
                 customElements.define('x-a',A); log.push('|'); customElements.define('x-b',B); log.join('')",
                "A+#one|B+true",
            ),
            (
                "log.length=0; var a=document.createElement('x-a'); log.push('|'); document.body.append(a);
                 log.push('|'); a.remove(); log.join('')",
                "|A+#B+true|B-",
            ),
        ],
    );
}

#[test]
fn copies_take_clonable_roots_and_adoption_takes_every_root() {
    page(
        "<div id=h></div>",
        &[
            (
                "var h=$('#h'); h.attachShadow({mode:'open',clonable:true}).innerHTML='<p>a<b>c</b></p>';
                 var plain=document.createElement('div'); plain.attachShadow({mode:'open'});
                 [h.cloneNode().shadowRoot.innerHTML,h.cloneNode(true).shadowRoot!==h.shadowRoot,
                  plain.cloneNode(true).shadowRoot,document.importNode(h).shadowRoot.clonable].join('|')",
                "<p>a<b>c</b></p>|true||true",
            ),
            (
                "var d=document.implementation.createHTMLDocument(''),r=h.shadowRoot; d.body.append(d.adoptNode(h));
                 [h.shadowRoot===r,r.ownerDocument===d,r.host===h,r.innerHTML].join('|')",
                "true|true|true|<p>a<b>c</b></p>",
            ),
        ],
    );
}

#[test]
fn style_sheets_belong_to_their_tree() {
    page(
        "<style>a{}</style><div id=h></div><div id=k></div>",
        &[
            (
                "var r=$('#h').attachShadow({mode:'open'}),q=$('#k').attachShadow({mode:'open'});
                 r.innerHTML='<style>b{}</style><style>c{}</style>';
                 var s=new CSSStyleSheet(); s.replaceSync('p{color:red}');
                 r.adoptedStyleSheets=[s]; q.adoptedStyleSheets.push(s);
                 [document.styleSheets.length,r.styleSheets.length,r.styleSheets[0].cssRules[0].selectorText,
                  r.adoptedStyleSheets.length,r.adoptedStyleSheets===r.adoptedStyleSheets,q.adoptedStyleSheets[0]===s,
                  document.adoptedStyleSheets.length].join()",
                "1,2,b,1,true,true,0",
            ),
            (
                "s.insertRule('i{}'); [error(()=>r.adoptedStyleSheets.push(document.styleSheets[0])),
                  r.adoptedStyleSheets.length].join()",
                "NotAllowedError,1",
            ),
        ],
    );
}

#[test]
fn markup_can_include_the_roots_it_is_asked_for() {
    page(
        "<main><div id=h>l</div></main>",
        &[(
            "var r=$('#h').attachShadow({mode:'open',serializable:true}); r.innerHTML='<i>s</i>';
             [$('main').getHTML(),$('main').getHTML({serializableShadowRoots:true}),
              $('#h').getHTML({shadowRoots:[r]})].join('|')",
            "<div id=\"h\">l</div>|<div id=\"h\"><template shadowrootmode=\"open\" shadowrootserializable=\"\">\
             <i>s</i></template>l</div>|<template shadowrootmode=\"open\" shadowrootserializable=\"\"><i>s</i></template>l",
        )],
    );
}
