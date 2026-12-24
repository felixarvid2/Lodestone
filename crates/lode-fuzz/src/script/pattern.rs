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
