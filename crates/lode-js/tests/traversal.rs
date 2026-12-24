use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};

fn check(src: &'static str, expected: &'static str) {
    std::thread::Builder::new().stack_size(64<<20).spawn(move||{
        let d=lode_html::parse_document("<!doctype html><body><main id=m class=here>t<a id=a>A</a><!--x--><b>B</b></main><template><i id=inert>X</i></template></body>").document;
        let mut js=JsContext::new(Limits::default());
        js.attach_document(Rc::new(RefCell::new(d))).unwrap();
        js.eval("const m=document.getElementById('m'),a=document.getElementById('a'),b=m.lastElementChild,t=document.querySelector('template'),out=[]").unwrap();
        js.eval(src).unwrap();
        assert_eq!(js.eval("out.join('|')"),Ok(Value::String(expected.into())));
    }).unwrap().join().unwrap()
}

#[test]
fn text_and_comment_nodes_have_constructors() {
    check(
        r#"
        const x1=new Text('a'), c=new Comment(7), e=new Text(), n=new Comment(null);
        const own=x=>x.ownerDocument===document && x.parentNode===null;
        ;[x1 instanceof Text && x1.nodeType===3 && x1.data==='a' && own(x1),
         c instanceof Comment && c.nodeType===8 && c.data==='7' && own(c),
         e.data==='' && new Text(undefined).data==='' && n.data==='null',
         (()=>{try{Text('a')}catch(x){return x instanceof TypeError}})(),
         (()=>{try{new CharacterData()}catch(x){return x instanceof TypeError}})()].forEach(x=>out.push(x))
    "#,
        "true|true|true|true|true",
    );
}

#[test]
fn attributes_are_live_and_ordered() {
    check(
        r#"
        const attrs=m.attributes,id=attrs.id;
        out.push(attrs===m.attributes,attrs instanceof NamedNodeMap,id instanceof Attr,id===attrs[0],id===attrs.getNamedItem('ID'),
        id.name,id.ownerElement===m,attrs.item(2)===null,m.hasAttribute('Id'),m.toggleAttribute('HIDDEN'),m.toggleAttribute('hidden',true));
        m.id='changed'; out.push(id.value,[...attrs].map(x=>x.name).join(),attrs.length,m.toggleAttribute('hidden',false),m.getAttributeNames().join());
        try {m.toggleAttribute('bad name')}catch(e){out.push(e.name)}
    "#,
        "true|true|true|true|true|id|true|true|true|true|true|changed|id,class,hidden|3|false|id,class|InvalidCharacterError",
    );
}

#[test]
fn live_children_include_text_and_comments_only_in_node_lists() {
    check(
        r#"
        const c=m.children,n=m.childNodes;
        out.push(c===m.children,n===m.childNodes,c instanceof HTMLCollection,n instanceof NodeList,c.length,n.length,c.namedItem('a')===a,
        m.childElementCount,m.firstElementChild===a,m.lastChild===b,a.nextElementSibling===b,b.previousElementSibling===a,
        b.previousSibling.nodeName,b.previousSibling.parentElement===m,document.documentElement.parentElement===null,
        m.contains(b),m.contains(m),m.contains(null),b.contains(m));
        a.remove();out.push(c.length,n.length,c[0]===b,m.contains(a));
    "#,
        "true|true|true|true|2|4|true|2|true|true|true|true|#comment|true|true|true|true|false|false|1|3|true|false",
    );
}

#[test]
fn element_matching_supports_scope_combinators_and_detached_subtrees() {
    check(
        r#"
        out.push(a.matches('main > a:first-child'),b.matches(':scope'),b.matches('a + b'),b.closest('body .here')===m,
            b.closest(':scope')===b,m.closest('aside')===null);
        for (const f of ['matches','closest']) try{b[f]('??')}catch(e){out.push(e.name)}
        m.remove();out.push(m.matches('.here'),b.closest('main')===m,a.matches('body a'));
    "#,
        "true|true|true|true|true|true|SyntaxError|SyntaxError|true|true|false",
    );
}

#[test]
fn variadic_mutations_coerce_strings_move_nodes_and_skip_moving_refs() {
    check(
        r#"
        m.prepend('0',b);m.append('1',a,'2');out.push(m.textContent);
        b.before('pre',b,'end');a.after('x',b);out.push(m.textContent);
        a.replaceWith(a,'new');out.push(m.textContent);
        m.replaceChildren('start',b,a,b,'end');out.push(m.textContent,m.childElementCount);
        m.replaceChildren();out.push(m.childNodes.length);a.before('ignored');
    "#,
        "0Bt1A2|0preendt1AxB2|0preendt1AnewxB2|startABend|2|0",
    );
}

#[test]
fn fragments_are_drained_and_queue_one_change_per_parent() {
    check(
        r#"
        const f=document.createDocumentFragment(),g=new DocumentFragment();
        f.append(a,'hi',b);out.push(f.nodeType,f.nodeName,f instanceof Node,f.querySelector('b')===b,f.getElementById('a')===a);
        const mo=new MutationObserver(()=>{});mo.observe(f,{childList:true});mo.observe(m,{childList:true});
        out.push(m.appendChild(f)===f,f.childNodes.length,m.textContent,mo.takeRecords().map(r=>[r.addedNodes.length,r.removedNodes.length].join()).join(';'));
        g.append('x','y');m.insertBefore(g,a);out.push(m.textContent);m.replaceChild(f,a);out.push(m.textContent);
    "#,
        "11|#document-fragment|true|true|true|true|0|tAhiB|0,3;3,0|txyAhiB|txyhiB",
    );
}

#[test]
fn template_contents_and_deep_clones_are_independent() {
    check(
        r#"
        const c=t.content,mo=new MutationObserver(()=>out.push('leak'));mo.observe(document,{subtree:true,childList:true});
        out.push(t instanceof HTMLTemplateElement,c instanceof DocumentFragment,c===t.content,c.parentNode===null,
        c.getElementById('inert').textContent,t.childNodes.length,t.textContent,document.contains(c.firstChild),c.contains(c.firstChild));
        c.append('new');const copy=t.cloneNode(true);out.push(copy.content.textContent,copy.content!==c,copy.content.firstChild!==c.firstChild);
        const shallow=m.cloneNode(),deep=m.cloneNode(true);
        out.push(shallow.id,shallow.childNodes.length,deep.innerHTML===m.innerHTML,deep.parentNode===null);
        const doc=document.cloneNode(true);out.push(doc!==document,doc.querySelector('#a').ownerDocument===doc);
        const fresh=document.createElement('template');fresh.content.append('ok');out.push(fresh.innerHTML);
    "#,
        "true|true|true|true|X|0||false|true|Xnew|true|true|m|0|true|true|true|true|ok",
    );
}

#[test]
fn validation_is_atomic_and_normalize_preserves_first_nonempty_node() {
    check(
        r#"
        const f=new DocumentFragment();f.append(document.createElement('p'),document.createElement('q'));
        for (const fail of [()=>document.append(f),()=>document.replaceChildren(f),()=>document.prepend('x'),()=>a.append(m),
            ()=>a.replaceWith(m),()=>f.appendChild(f),()=>t.content.append(t),()=>m.replaceChildren('x',document)]){
            try{fail()}catch(e){out.push(e.name)}
        }
        out.push(f.children.length,m.textContent);const s=document.createTextNode('left');
        m.replaceChildren('',s,'right',a,'','end','');a.append('b','c');m.normalize();
        out.push(m.childNodes.length,s===m.firstChild,s.data,a.childNodes.length,m.textContent);
    "#,
        "HierarchyRequestError|HierarchyRequestError|HierarchyRequestError|HierarchyRequestError|HierarchyRequestError|HierarchyRequestError|HierarchyRequestError|HierarchyRequestError|2|tAB|3|true|leftright|1|leftrightAbcend",
    );
}

#[test]
fn document_metadata_collections_and_inert_document_lifecycle() {
    check(
        r#"
        const forms=document.forms,images=document.images,links=document.links,scripts=document.scripts,
              names=document.getElementsByName('x');
        document.title='  Hello   page  ';out.push(document.title,document.head.firstElementChild.textContent);
        out.push(document.activeElement===document.body,document.hasFocus(),document.readyState,document.URL,
            document.characterSet,document.compatMode,document.visibilityState,document.hidden);
        m.innerHTML='<form name=x></form><img name=x><a href="x">a</a><a>plain</a><area href=""><script>void 0</script>';
        out.push(forms===document.forms,forms.namedItem('x')===m.firstChild,images.length,links.length,scripts.length,names instanceof NodeList,names.length);
        m.firstChild.remove();out.push(forms.length,names.length);
        const doc=new DOMParser().parseFromString('<p>x</p>','text/html');
        out.push(doc.readyState,doc.hidden,doc.visibilityState,doc.hasFocus(),doc.activeElement===null,doc.compatMode);
    "#,
        "Hello page|  Hello   page  |true|false|complete|about:blank|UTF-8|CSS1Compat|visible|false|true|true|1|2|1|true|2|0|1|complete|true|hidden|false|true|BackCompat",
    );
}
