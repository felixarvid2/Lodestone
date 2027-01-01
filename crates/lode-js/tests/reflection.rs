use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};

fn check(src: &'static str, expected: &'static str) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let d = lode_html::parse_document(
                "<body><p id=p class=' one  one two ' data-user-id=3>text</p>",
            )
            .document;
            let mut js = JsContext::new(Limits::default());
            js.attach_document(Rc::new(RefCell::new(d))).unwrap();
            js.eval("const p=document.getElementById('p')").unwrap();
            assert_eq!(js.eval(src), Ok(Value::String(expected.into())));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn live_tokens_deduplicate_and_mutate_the_class_in_order() {
    check(
        r#"
        const t=p.classList;
        const out=[t===p.classList,t instanceof DOMTokenList,t.length,t[0],t.item(2)===null,t[2]===undefined,t.value];
        t.add('one','three');t.remove('two','two');
        out.push(t.toggle('new',false),t.toggle('new'),t.replace('three','one'),t.replace('x','y'),p.className);
        p.setAttribute('class','z y y');
        out.push([...t].join(),Object.keys(t).join(),[...t.entries()].join(';'),t.contains('y'));
        t.value='  test  test '; out.push(String(t),t.contains('test'));
        p.classList='bye';out.push(t.value);
        out.join('|')
    "#,
        "true|true|2|one|true|true| one  one two |false|true|true|false|one new|z,y|0,1|0,z;1,y|true|  test  test |true|bye",
    );
}

#[test]
fn invalid_tokens_are_atomic_and_arguments_run_before_mutation() {
    check(
        r#"
        const t=p.classList, out=[];
        for (const f of [()=>t.add('not-added',''),()=>t.remove('one','a\tb'),()=>t.replace('x',''),()=>t.item()]){
            try{f()}catch(e){out.push(e.name)}
        }
        out.push(t.value);t.add({toString(){p.className='a';return 'b'}});
        out.push(p.className,t.toggle('b',true),t.toggle('a',false),t.value);
        p.removeAttribute('class');t.remove('ghost');out.push(p.getAttribute('class')===null);
        out.join('|')
    "#,
        "SyntaxError|InvalidCharacterError|SyntaxError|TypeError| one  one two |a b|true|false|b|true",
    );
}

#[test]
fn dataset_handles_double_dashes_enumeration_deletion_and_prototype_names() {
    check(
        r#"
        const d=p.dataset;
        const out=[d===p.dataset,d instanceof DOMStringMap,d.userId];
        d.userId=42;d['a-B']=null;d.__proto__='ok';d.constructor='x';d.toString='y';
        out.push(p.getAttribute('data-user-id'),p.getAttribute('data-a--b'),Object.keys(d).join(),d.__proto__,d.constructor,d.toString);
        p.setAttribute('data-user-id','8');out.push(d.userId);delete d.userId;
        out.push('userId' in d,p.getAttribute('data-user-id')===null);
        try{d['bad-name']='x'}catch(e){out.push(e.name)}
        try{d['bad name']='x'}catch(e){out.push(e.name)}
        out.join('|')
    "#,
        "true|true|3|42|null|userId,a-B,__proto__,constructor,toString|ok|x|y|8|false|true|SyntaxError|InvalidCharacterError",
    );
}

#[test]
fn reflected_attributes_follow_both_directions_and_their_idl_types() {
    check(
        r#"
        const out=[p.id,p.title,p.lang,p.hidden,p.dir,p.tabIndex,document.createElement('button').tabIndex];
        p.id='r';p.title=42;p.lang='sv';p.dir='RTL';p.hidden='until-found';p.tabIndex=12.8;
        out.push(document.getElementById('r')===p,p.getAttribute('title'),p.getAttribute('lang'),p.getAttribute('dir'),p.dir,p.hidden,p.getAttribute('tabindex'));
        p.setAttribute('dir','bad');p.setAttribute('tabindex',' -3');p.setAttribute('title','now');p.hidden=false;
        out.push(p.dir,p.tabIndex,p.title,p.getAttribute('hidden')===null);
        p.setAttribute('hidden','false');out.push(p.hidden);out.join('|')
    "#,
        "p|||false||-1|0|true|42|sv|RTL|rtl|until-found|12||-3|now|true|true",
    );
}

#[test]
fn class_token_cap_and_missing_arguments_leave_no_partial_write() {
    check(
        r#"
        const t=p.classList;const out=[];
        try{t.toggle()}catch(e){out.push(e.name)}
        try{t.add(...Array.from({length:4096},(_,i)=>'n'+i))}catch(e){out.push(e.name)}
        out.push(t.value);out.join('|')
    "#,
        "TypeError|RangeError| one  one two ",
    );
}

#[test]
fn heading_offset_and_reset_reflect_and_change_matching() {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            let d = lode_html::parse_document(
                "<body><div id=p><h1 id=h></h1></div><h2 id=other></h2></body>",
            )
            .document;
            let mut js = JsContext::new(Limits::default());
            js.attach_document(Rc::new(RefCell::new(d))).unwrap();
            assert_eq!(
                js.eval(
                    r#"
                    const h=document.getElementById('h'), p=document.getElementById('p'), out=[];
                    out.push(h.headingOffset, h.headingReset, p.headingOffset, p.headingReset);
                    out.push(h.matches(':heading'), h.matches(':heading(1)'));
                    h.headingOffset=3;
                    out.push(h.getAttribute('headingoffset'), h.headingOffset, h.matches(':heading(4)'), h.matches(':heading(1)'));
                    p.headingOffset=3;
                    out.push(h.matches(':heading(4)'), h.matches(':heading(7)'));
                    h.headingReset=true;
                    out.push(h.getAttribute('headingreset'), h.headingReset, h.matches(':heading(4)'), h.matches(':heading(7)'));
                    h.headingReset=false;
                    out.push(h.hasAttribute('headingreset'), h.matches(':heading(7)'));
                    h.headingOffset=20;
                    out.push(h.getAttribute('headingoffset'), h.headingOffset, h.matches(':heading(9)'));
                    h.setAttribute('headingoffset','-3');out.push(h.headingOffset);
                    h.setAttribute('headingoffset',' 2 ');out.push(h.headingOffset);
                    h.setAttribute('headingoffset','abc');out.push(h.headingOffset);
                    h.headingOffset=-1;out.push(h.getAttribute('headingoffset'),h.headingOffset);
                    h.removeAttribute('headingoffset');out.push(h.headingOffset);
                    out.join('|')
                    "#
                ),
                Ok(Value::String(
                    "0|false|0|false|true|true|3|3|true|false|false|true||true|true|false|false|true|20|8|true|0|2|0|0|0|0"
                        .into()
                ))
            );
            // A prefixed element in the XHTML namespace is an HTML heading too.
            assert_eq!(
                js.eval(
                    r#"
                    const e=document.createElementNS('http://www.w3.org/1999/xhtml','h:h3');
                    document.body.append(e);
                    e.matches(':heading(3)')&&e.matches(':heading')&&!e.matches(':heading(2)')
                    "#
                ),
                Ok(Value::Bool(true))
            );
            // Detached elements and detached ancestors work too, as the headingoffset tests use
            // them before insertion.
            assert_eq!(
                js.eval(
                    r#"
                    const el=document.createElement('h1');
                    const ok1=el.matches(':heading(1)')&&el.headingOffset===0&&el.headingReset===false;
                    const parent=document.createElement('div');
                    parent.append(el);
                    parent.headingOffset=3;
                    const ok2=el.matches(':heading(4)')&&!el.matches(':heading(1)');
                    el.headingReset=true;
                    ok1&&ok2&&el.matches(':heading(1)')&&!el.matches(':heading(4)')
                    "#
                ),
                Ok(Value::Bool(true))
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
