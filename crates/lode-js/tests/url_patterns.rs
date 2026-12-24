//! Exercise the real lazy globals, including conversion and capture names.
use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};

fn check(src: &'static str) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let doc = lode_html::parse_document("<!doctype html>").document;
            let mut js = JsContext::new(Limits::default());
            js.attach_document(Rc::new(RefCell::new(doc))).unwrap();
            let prelude = r#"
          function ok(value, message){if(!value)throw Error(message)}
          function invalid(pattern){
            try{new URLPattern(pattern)}catch(e){if(e instanceof TypeError)return; throw e}
            throw Error("accepted "+JSON.stringify(pattern));
          }
        "#;
            assert_eq!(
                js.eval(&format!("{prelude}\n{src}\ntrue")),
                Ok(Value::Bool(true))
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn separates_components_without_splitting_groups_or_ipv6_addresses() {
    check(
        r###"
        const p=new URLPattern("https://user\\:password@[\\:\\:a\\::end]:8443/:id(\\d+)\\?mode=:mode#here");
        const r=p.exec("https://user:password@[::a:1]:8443/21?mode=read#here");
        ok(r.hostname.groups.end==="1"&&r.pathname.groups.id==="21"&&r.search.groups.mode==="read","components");
        ok(p.hostname==="[\\:\\:a\\::end]"&&p.port==="8443","IPv6");
        const q=new URLPattern("https://(dev(?:-one)?\\.)?example.org:8080?flag=:flag");
        ok(q.test("https://dev-one.example.org:8080/?flag=x")&&q.pathname==="/","optional group");
        ok(q.exec("https://example.org:8080/?flag=y").hostname.groups[0]===undefined,"absent");
        invalid({hostname:"[\\:\\:G\\::address]"});
        invalid({protocol:"111"});
        invalid({port:"99999"});
    "###,
    )
}

#[test]
fn parameter_names_use_identifier_code_points_not_url_escaping() {
    check(
        r###"
        const p=new URLPattern({hostname:":Café.test",pathname:"/å/:𠀀/:é",search:"id=:℘"});
        const r=p.exec("https://shop.test/å/one/two?id=three");
        ok(p.pathname==="/%C3%A5/:𠀀/:é","pattern");
        ok(r.hostname.groups.Café==="shop"&&r.pathname.groups["𠀀"]==="one","non-BMP");
        ok(r.pathname.groups["é"]==="two"&&r.search.groups["℘"]==="three","combining marks");
        invalid({pathname:"/:💡"});
        invalid({pathname:"/:1"});
        invalid({pathname:"/:🪸/end"});
        invalid({pathname:"/:Ø/:Ø"});
    "###,
    )
}

#[test]
fn opaque_paths_preserve_spaces_and_slashes_in_captures() {
    check(
        r###"
        const p=new URLPattern("data\\:text/plain,Hi :name");
        ok(p.exec("data:text/plain,Hi a/b").pathname.groups.name==="a/b","opaque slash");
        ok(p.hostname===""&&p.port===""&&p.pathname==="text/plain,Hi :name","opaque parts");
        const q=new URLPattern({protocol:"(data|mailto)",pathname:"a b"});
        ok(q.test({protocol:"data",pathname:"a b"})&&q.pathname==="a b","opaque");
        const special=new URLPattern({protocol:"(data|https)",pathname:"a b"});
        ok(!special.test({protocol:"data",pathname:"a b"})&&special.pathname==="a%20b","special");
        const noPath=new URLPattern("data:#tag");
        ok(noPath.pathname===""&&noPath.search===""&&noPath.test("data:#tag"),"empty");
        const port=new URLPattern({port:"80"});
        ok(port.test({port:"8\t0"})&&!port.test({protocol:"http",port:"80"}),"default");
    "###,
    )
}

#[test]
fn getters_round_trip_escaped_boundaries_and_disambiguate_groups() {
    check(
        r###"
        for(const [a,b] of [["/:id\\x","{/:id}x"],["{abc}","abc"],["/(.*)","/*"],
            [":x{}(.*)","{:x}(.*)"],["(foo)?(.*)","(foo)?*"],[":x..",":x.."],["../file","../file"]]){
            const p=new URLPattern({pathname:a});
            ok(p.pathname===b&&new URLPattern({pathname:b}).pathname===b,a+" -> "+p.pathname);
        }
        const wildcard=new URLPattern({pathname:"(.*)"});
        ok(!wildcard.hasRegExpGroups&&wildcard.exec({pathname:""}).pathname.groups[0]==="","wildcard");
        ok(new URLPattern({pathname:":name*"}).exec({pathname:""}).pathname.groups.name==="","zero repeats");
        const opt=new URLPattern({pathname:"*{}**?"});
        ok(opt.exec({pathname:"a"}).pathname.groups[1]===undefined,"nonparticipating optional");
    "###,
    )
}

#[test]
fn finite_ascii_sets_and_local_captures_stay_within_the_matcher() {
    check(
        r###"
        const p=new URLPattern({pathname:"/:slug([[a-z]--[dq]]+)/:n([\\d&&[2-5]])"});
        ok(p.hasRegExpGroups&&p.test({pathname:"/seat/3"}),"inside");
        ok(!p.test({pathname:"/seed/2"})&&!p.test({pathname:"/seat/6"}),"outside");
        const q=new URLPattern({pathname:"/:word((?<local>a)(?:b|c))/:tail"});
        const g=q.exec({pathname:"/ac/rest"}).pathname.groups;
        ok(g.word==="ac"&&g.tail==="rest"&&!Object.hasOwn(g,"local"),"capture slots");
        invalid({pathname:"/((?R))"});
        invalid({pathname:"/((a))"});
        invalid({pathname:"/((?<x>a)(?<x>b))"});
        invalid({pathname:"/([a&&])"});
        invalid({pathname:"/([a-z--q])"});
        invalid({pathname:"/([a&&b--c])"});
        const empty=new URLPattern({pathname:"/([[a]--a])"});
        ok(!empty.test({pathname:"/a"})&&!empty.test({pathname:"/z"}),"empty set");
        const fold=new URLPattern({pathname:"/([[A-Z]--[a]])"},{ignoreCase:true});
        ok(!fold.test({pathname:"/A"})&&fold.test({pathname:"/b"}),"fold before subtraction");
        invalid({pathname:"/("+"(?:".repeat(26)+"a"+")".repeat(27)});
        invalid({pathname:"/("+"[".repeat(26)+"a&&a"+"]".repeat(26)+")"});
    "###,
    )
}

#[test]
fn url_inputs_keep_ascii_labels_and_leading_empty_file_segments() {
    check(
        r#"
        const p=new URLPattern({hostname:"*",pathname:"*"});
        const r=p.exec("file://XN--//test");
        ok(r.hostname.input==="xn--"&&r.pathname.input==="//test","file record");
        ok(p.exec("https://a.XN--pokxncvks/").hostname.input==="a.xn--pokxncvks","ASCII domain");
    "#,
    );
}
