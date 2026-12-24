//! Exercise finite class operations against a direct predicate. Only byte
//! literals enter the program. The test never navigates or resolves a host.
use super::{EventLoop, SOURCE_BYTES, STEPS, Value};

const MODEL: &str = r#"
(bytes=>{
    const digits="0123456789",op=bytes[0]&32?"&&":"--";
    const lo=(bytes[1]||0)%5,hi=5+(bytes[2]||0)%5;
    const name=bytes[0]&64?"café":"𠀀";
    const expr="/:"+name+"([[0-9]"+op+"["+lo+"-"+hi+"]])";
    const pattern=new URLPattern({pathname:expr});
    if(pattern.pathname!==expr||!pattern.hasRegExpGroups)return false;
    const url="https://example.test/";
    for(const n of bytes.slice(0,4)){
        const d=n%10,inside=d>=lo&&d<=hi;
        const result=pattern.exec(url+digits[d]);
        if(!!result!==((op==="&&")===inside))return false;
        if(result&&result.pathname.groups[name]!==digits[d])return false;
    }
    const opaque=new URLPattern("data\\:text/plain,:data");
    return opaque.exec("data:text/plain,"+lo+"/"+hi).pathname.groups.data===lo+"/"+hi;
})
"#;

pub(super) fn check(page: &mut EventLoop, data: &[u8]) {
    let bytes = &data[..data.len().min(STEPS)];
    let src = format!("{MODEL}({bytes:?})");
    assert!(src.len() <= SOURCE_BYTES);
    assert_eq!(
        page.run_script_now(&src).unwrap().result,
        Ok(Value::Bool(true)),
        "URLPattern input {bytes:?}"
    );
}

#[test]
fn positive_and_negative_membership_survive_serialization() {
    for first in [18, 50, 82, 114] {
        super::fuzz_script(&[first, 3, 4, 0]);
    }
}

// Hostless records with an empty first path segment need a serialization
// marker. It must not leak into pathname or survive a host assignment.
pub(super) fn paths(page: &mut EventLoop, data: &[u8]) {
    const PATHS: &str = r##"
    (bytes=>{
        const parts=["","/","//","..","%2E","\\","\t","%","?","#","abc","å"," "];
        let path="//";
        for(const n of bytes)path+=parts[n%parts.length];
        const u=new URL("test:/initial?p=1#end"),p=u.searchParams;
        u.pathname=path;
        const copy=new URL(u.href),s=u.pathname;
        if(copy.pathname!==s||copy.href!==u.href||copy.host||copy.search!=="?p=1"||copy.hash!=="#end")return false;
        u.hostname="example.test";
        if(u.pathname!==s||u.host!=="example.test"||u.searchParams!==p)return false;
        p.append("p","2");
        return u.href==="test://example.test"+s+"?p=1&p=2#end";
    })
    "##;
    let bytes = &data[..data.len().min(STEPS)];
    let src = format!("{PATHS}({bytes:?})");
    assert!(src.len() <= SOURCE_BYTES);
    assert_eq!(
        page.run_script_now(&src).unwrap().result,
        Ok(Value::Bool(true)),
        "URL path input {bytes:?}"
    );
}

#[test]
fn hostless_paths_keep_their_segments_on_round_trip() {
    for case in [
        &[19, 1, 2, 3][..],
        &[51, 0, 9, 10],
        &[83, 3, 7, 9, 2, 4, 0, 5, 12, 6],
    ] {
        super::fuzz_script(case);
    }
}
