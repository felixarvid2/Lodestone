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
