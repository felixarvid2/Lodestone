//! Byte streams must preserve a detached reader's prefix through
//! re-acquisition. Only bounded decimal byte literals enter the program.
use super::{EventLoop, SOURCE_BYTES, STEPS, Value};

const MODEL: &str = r#"
(async bytes=>{
    const mode=bytes[0]>>5,cut=1+(bytes[1]||0)%(bytes.length-1);
    let c;
    const s=new ReadableStream({type:"bytes",start(controller){c=controller}});
    const a=s.getReader({mode:"byob"});
    const buffer=new ArrayBuffer(bytes.length+5);
    const old=a.read(new Uint8Array(buffer,2,bytes.length),{min:bytes.length});
    if(buffer.byteLength)return false;
    const first=c.byobRequest;
    first.view.set(bytes.subarray(0,cut));first.respond(cut);
    if(first.view!==null)return false;
    const req=c.byobRequest;
    if(req.view.byteOffset!==2+cut)return false;
    if(mode&4){
        await a.cancel();
        const result=await old;
        return result.done&&result.value===undefined&&req.view===null;
    }
    a.releaseLock();
    try{await old;return false}catch(e){if(!(e instanceof TypeError))return false}
    const reader=s.getReader(mode&2?{mode:"byob"}:undefined);
    if(mode&1){
        req.view.set(bytes.subarray(cut));
        req.respondWithNewView(req.view);
    }else c.enqueue(bytes.slice(cut));
    if(c.byobRequest!==null||req.view!==null)return false;
    c.close();
    let at=0;
    // At most four chunks and EOF within the existing microtask budget.
    for(let i=0;i<5;i++){
        const result=await reader.read(new Uint8Array(6+(bytes[i]||0)%7));
        if(result.done)return at===bytes.length;
        for(const v of result.value)if(v!==bytes[at++])return false;
    }
    return false;
})
"#;

pub(super) fn check(page: &mut EventLoop, data: &[u8]) {
    let bytes = &data[..data.len().min(STEPS)];
    if bytes.len() < 2 {
        return;
    }
    let src = format!(
        "{MODEL}(new Uint8Array({bytes:?})).then(x=>globalThis.streamResult=x,()=>globalThis.streamResult=false);true"
    );
    assert!(src.len() <= SOURCE_BYTES);
    assert_eq!(
        page.run_script_now(&src).unwrap().result,
        Ok(Value::Bool(true))
    );
    assert_eq!(
        page.js_mut().eval("streamResult"),
        Ok(Value::Bool(true)),
        "reader handoff {bytes:?}"
    );
    assert_eq!(page.queued_microtasks(), 0);
    assert_eq!(page.queued_tasks(), 0);
}

#[test]
fn cancel_or_resume_a_partially_filled_request() {
    for mode in 0..8 {
        let first = mode * 32 + 21;
        super::fuzz_script(&[first, 1]);
        let mut bytes = [0; STEPS];
        bytes[0] = first;
        super::fuzz_script(&bytes);
    }
}
