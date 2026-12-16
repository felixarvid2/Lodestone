//! Exercise the body readers without ever opening a connection. The source
//! contains decimal byte literals only. All MIME types and field syntax are
//! fixed by the harness, and a separate branch supplies arbitrary wire bytes.
use super::{Document, EventLoop, Rc, SOURCE_BYTES, Value, Write};
use lode_js::dom::fetch::{Failure, FetchHost, Request};

struct Offline;
impl FetchHost for Offline {
    fn normalize(&self, _: &mut Request) -> Result<(), Failure> {
        Err(Failure::Network)
    }
    fn start(&self, _: &Document, _: &lodestone::Url, _: Request) -> Result<u64, Failure> {
        panic!("reading a local response started a network request");
    }
    fn abort(&self, _: u64) {}
}

const MAX_DATA: usize = 256;
const CHECK: &str = r#"
(async bytes=>{
    const file=new File([bytes],"a.bin",{type:"application/octet-stream"});
    const transfer=new DataTransfer(), form=document.createElement("form");
    transfer.items.add("text","text/plain");
    transfer.items.add(file);
    form.innerHTML='<input type=file name=x>';
    form.firstChild.files=transfer.files;
    const fields=new FormData(form);
    fields.append("x","end");
    const response=new Response(fields);
    const pair=(await response.formData()).getAll("x");
    if(!response.bodyUsed||pair.length!==2||pair[1]!=="end"||!(pair[0] instanceof File)
       ||pair[0].name!==file.name||pair[0].size!==bytes.length)return false;
    const restored=await pair[0].bytes();
    for(let i=0;i<restored.length;i++)if(restored[i]!==bytes[i])return false;
    const url=new Response(bytes,{headers:{"Content-Type":"application/x-www-form-urlencoded"}});
    if(!((await url.formData()) instanceof FormData)||!url.bodyUsed)return false;
    // Vary either the part headers or the body and final delimiter.
    const head='--x\r\nContent-Disposition: form-data; name="x"';
    const raw=new Blob([head,bytes[0]&16?"\r\n\r\n":"; ",bytes.subarray(1),
        bytes[0]&32?"":"\r\n--x--"],{type:"multipart/form-data; boundary=x"});
    const wire=new Response(raw);
    try{
        if(!((await wire.formData()) instanceof FormData))return false;
    }catch(e){
        if(!(e instanceof TypeError))return false;
    }
    return wire.bodyUsed;
})(new Uint8Array(["#;

pub(super) fn check(page: &mut EventLoop, data: &[u8]) {
    page.js_mut().attach_fetch(Rc::new(Offline)).unwrap();
    let mut src = String::from(CHECK);
    for b in data.iter().take(MAX_DATA) {
        write!(src, "{b},").unwrap();
    }
    src.push_str("])).then(ok=>globalThis.formResult=ok,()=>globalThis.formResult=false);true");
    assert!(src.len() <= SOURCE_BYTES);
    assert_eq!(
        page.run_script_now(&src).unwrap().result,
        Ok(Value::Bool(true))
    );
    assert_eq!(page.js_mut().eval("formResult"), Ok(Value::Bool(true)));
    assert_eq!(page.queued_microtasks(), 0);
    assert_eq!(page.queued_tasks(), 0);
    assert_eq!(page.timer_count(), 0);
}

#[test]
fn arbitrary_bytes_stay_in_the_body() {
    for b in [14, 30, 46, 62] {
        let mut bytes = vec![b];
        bytes.extend(0..=255);
        super::fuzz_script(&bytes);
    }
    super::fuzz_script(b"\x0efilename=\"a;b\"\r\n\r\n\xff");
    super::fuzz_script(b"\x1e\r\n--x\r\ncontent-disposition: form-data; name=y\r\n\r\nz");
}
