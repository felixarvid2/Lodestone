//! Observable lock lifetimes and shutdown across the Streams API.
//! These tests must complete in the job queue. A promise that never settles fails the test.
use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};

const HELPERS: &str = r#"
function check(value,message){if(!value)throw Error(message)}
async function rejects(p,reason){
    try{await p}catch(e){
        if(reason===TypeError ? e instanceof TypeError : e===reason)return;
        throw Error("wrong rejection: "+e);
    }
    throw Error("expected rejection");
}
function gate(){
    let release;
    const promise=new Promise(resolve=>{release=resolve});
    return {promise,release};
}
"#;

fn run(script: &'static str) {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(move || {
            let d = lode_html::parse_document("<!doctype html><body>").document;
            let mut context = JsContext::new(Limits::default());
            context.attach_document(Rc::new(RefCell::new(d))).unwrap();
            let code = format!(
                "{HELPERS}\nlet result='pending'; (async()=>{{{script}}})().then(\
                 ()=>result='ok',e=>result=String(e));true"
            );
            assert_eq!(context.eval(&code), Ok(Value::Bool(true)));
            assert_eq!(context.eval("result"), Ok(Value::String("ok".into())));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn reader_closed_belongs_to_one_lock_even_with_a_pending_read() {
    run(r#"
for(const bytes of [false,true]){
    let control;
    const stream=new ReadableStream({type:bytes?"bytes":undefined,start(c){control=c}});
    const reader=stream.getReader(bytes?{mode:"byob"}:undefined);
    const pending=reader.read(new Uint8Array(4)),closed=reader.closed;
    check(closed===reader.closed,"stable closed");
    reader.releaseLock();
    const next=stream.getReader();
    check(reader.closed===closed&&next.closed!==closed,"independent locks");
    await rejects(pending,TypeError);
    await rejects(closed,TypeError);
    control.enqueue(Uint8Array.of(42));control.close();
    check((await next.read()).value[0]===42,"new reader");
    const complete=next.closed;
    await complete;next.releaseLock();
    await complete;
    await rejects(next.closed,TypeError);
}
"#);
}

#[test]
fn releasing_during_byob_conversion_keeps_the_callers_buffer() {
    run(r#"
const stream=new ReadableStream({type:"bytes"});
const r=stream.getReader({mode:"byob"}),bytes=new Uint8Array(4);
const result=r.read(bytes,{get min(){r.releaseLock();return 1}});
check(!stream.locked&&bytes.byteLength===4,"read lost its lock before transfer");
await rejects(result,TypeError);
await stream.cancel();
"#);
}

#[test]
fn releasing_a_writer_does_not_cancel_its_queued_writes() {
    run(r#"
const pause=gate(),seen=[];
const stream=new WritableStream({async write(chunk){seen.push(chunk);await pause.promise}});
const first=stream.getWriter();
const initial=first.ready;
check(initial===first.ready,"stable ready");
const write=first.write(1),pressure=first.ready,closed=first.closed;
check(pressure!==initial&&first.desiredSize===0,"pressure");
first.releaseLock();
const next=stream.getWriter();
check(next.ready!==pressure&&next.closed!==closed&&next.desiredSize===0,"inherited pressure");
await initial;
await rejects(pressure,TypeError);await rejects(closed,TypeError);
await rejects(first.close(),TypeError);await rejects(first.abort(),TypeError);
await rejects(first.write(2),TypeError);
pause.release();await write;await next.ready;
check(next.desiredSize===1&&seen.join()==="1","drained once");
await next.write(3);await next.close();
check(seen.join()==="1,3","new owner");
"#);
}

#[test]
fn writer_ready_tracks_pressure_transitions_and_close() {
    run(r#"
const pause=gate(),stream=new WritableStream({write(){return pause.promise}},{highWaterMark:2});
const writer=stream.getWriter(),initial=writer.ready;
const one=writer.write(1);
check(writer.ready===initial&&writer.desiredSize===1,"still writable");
const two=writer.write(2),pressure=writer.ready,three=writer.write(3);
check(writer.ready===pressure&&pressure!==initial&&writer.desiredSize===-1,"one pressure interval");
const end=writer.close();
await pressure;
check(writer.ready===pressure,"closing ends pressure before drain");
pause.release();await one;await two;await three;await end;
const closed=writer.closed;
check(writer.desiredSize===0,"closed size");
writer.releaseLock();
await pressure;await closed;
await rejects(writer.ready,TypeError);await rejects(writer.closed,TypeError);
"#);
}

#[test]
fn zero_watermark_stays_backpressured_after_a_write() {
    run(r#"
const writer=new WritableStream({},{highWaterMark:0}).getWriter();
let ready=false;
const pressure=writer.ready;
pressure.then(()=>{ready=true});
await writer.write("a");
check(!ready&&writer.ready===pressure&&writer.desiredSize===0,"still backpressured");
await writer.close();
check(ready&&writer.ready===pressure,"close unblocks ready");
"#);
}

#[test]
fn late_writers_observe_errors_and_release_replaces_only_settled_promises() {
    run(r#"
let controller;
const stream=new WritableStream({start(c){controller=c}});
const first=stream.getWriter(),before=first.ready,reason={};
controller.error(reason);
await before;
await rejects(first.closed,reason);await rejects(first.ready,reason);
const failed=first.closed;
first.releaseLock();await rejects(first.closed,TypeError);await rejects(failed,reason);
const second=stream.getWriter();
check(second.desiredSize===null,"errored size");
await rejects(second.ready,reason);await rejects(second.closed,reason);
await rejects(second.write(1),reason);
"#);
}

#[test]
fn a_reentrant_size_algorithm_cannot_write_into_the_next_lock() {
    run(r#"
let first,next;
const seen=[];
const stream=new WritableStream({write(v){seen.push(v)}},{
    size(value){
        if(value==="old"){first.releaseLock();next=stream.getWriter()}
        return 1;
    }
});
first=stream.getWriter();
await rejects(first.write("old"),TypeError);
check(next.desiredSize===1&&seen.length===0,"no hidden queue charge");
await next.write("new");await next.close();
check(seen.join()==="new","replacement still usable");
"#);
}

#[test]
fn a_closed_destination_stops_the_pipe_even_without_source_data() {
    run(r#"
for(const preventCancel of [false,true]){
    let cancelled;
    const source=new ReadableStream({cancel(e){cancelled=e}},{highWaterMark:0});
    const dest=new WritableStream();
    await dest.close();
    const pipe=source.pipeTo(dest,{preventCancel});
    await rejects(pipe,TypeError);
    check(!source.locked&&!dest.locked,"released");
    check(preventCancel?cancelled===undefined:cancelled instanceof TypeError,"cancel flag");
}
"#);
}

#[test]
fn destination_failure_interrupts_a_pending_read() {
    run(r#"
for(const preventCancel of [false,true]){
    let controller,cancelled,output;
    const pulling=gate(),reason={};
    const source=new ReadableStream({start(c){controller=c},pull(){pulling.release()},
        cancel(e){cancelled=e}},{highWaterMark:0});
    const dest=new WritableStream({start(c){output=c}});
    const pipe=source.pipeTo(dest,{preventCancel});
    await pulling.promise;
    output.error(reason);
    await rejects(pipe,reason);
    check(!source.locked&&!dest.locked,"released");
    if(preventCancel){
        check(cancelled===undefined,"not cancelled");
        controller.enqueue(7);
        check((await source.getReader().read()).value===7,"stale read removed");
    }else check(cancelled===reason,"cancel reason");
}
"#);
}

#[test]
fn zero_watermark_pipes_wait_without_pulling_and_observe_source_close() {
    run(r#"
let control,pulls=0,ended=false;
const source=new ReadableStream({start(c){control=c},pull(){pulls++}},{highWaterMark:0});
const sink=new WritableStream({close(){ended=true}},{highWaterMark:0});
const pipe=source.pipeTo(sink);
await 0;await 0;
check(pulls===0&&source.locked&&sink.locked,"pressure before first read");
control.close();await pipe;
check(ended&&!source.locked&&!sink.locked,"closed while waiting");
"#);
}

#[test]
fn source_error_while_backpressured_honors_prevent_abort() {
    run(r#"
for(const preventAbort of [false,true]){
    const reason={};let input,aborted,pulls=0;
    const stream=new ReadableStream({start(c){input=c},pull(){pulls++}},{highWaterMark:0});
    const sink=new WritableStream({abort(e){aborted=e}},{highWaterMark:0});
    const pipe=stream.pipeTo(sink,{preventAbort});
    await 0;input.error(reason);await rejects(pipe,reason);
    check(!pulls&&!stream.locked&&!sink.locked,"no demand");
    check(aborted===(preventAbort?undefined:reason),"abort flag");
    if(preventAbort)await sink.close();
}
"#);
}

#[test]
fn pipe_reads_up_to_capacity_and_drains_accepted_writes_before_abort() {
    run(r#"
const pause=gate(),two=gate(),signal=new AbortController(),events=[];
let pulls=0;
const source=new ReadableStream({
    pull(c){c.enqueue(++pulls);if(pulls===2)two.release()},
    cancel(reason){events.push("cancel "+reason)}
},{highWaterMark:0});
const sink=new WritableStream({
    async write(chunk){events.push("write "+chunk);await pause.promise;events.push("done "+chunk)},
    abort(reason){events.push("abort "+reason)}
},{highWaterMark:2});
const pipe=source.pipeTo(sink,{signal:signal.signal});
await two.promise;
for(let i=0;i<8;i++)await 0;
check(pulls===2&&events.join()==="write 1","two admitted, one in flight");
signal.abort("stop");await 0;
check(source.locked&&sink.locked&&events.length===1,"draining");
pause.release();await rejects(pipe,"stop");
check(events.join()==="write 1,done 1,write 2,done 2,abort stop,cancel stop","shutdown order");
check(!source.locked&&!sink.locked,"released after abort");
"#);
}

#[test]
fn piping_through_validates_options_synchronously_before_locking() {
    run(r#"
const source=new ReadableStream(),writable=new WritableStream(),readable=new ReadableStream();
let log="";
const options={
    get preventAbort(){log+="a"},get preventCancel(){log+="c"},
    get preventClose(){log+="x"},get signal(){log+="s";return {}}
};
let caught=false;
try{source.pipeThrough({readable,writable},options)}catch(e){caught=e instanceof TypeError}
check(caught&&log==="acxs"&&!source.locked&&!writable.locked,"synchronous validation");
log="";
const pipe=source.pipeTo(writable,options);
await rejects(pipe,TypeError);
check(log==="acxs"&&!source.locked&&!writable.locked,"promise rejection");
"#);
}

#[test]
fn final_write_survives_source_close_and_prevent_close_leaves_sink_usable() {
    run(r#"
const started=gate(),pause=gate(),log=[];
const source=new ReadableStream({start(c){c.enqueue(1);c.enqueue(2);c.close()}});
const dest=new WritableStream({
    async write(chunk){log.push(chunk);started.release();await pause.promise},
    close(){log.push("end")}
},{highWaterMark:3});
const pipe=source.pipeTo(dest,{preventClose:true});
await started.promise;await 0;
check(dest.locked&&source.locked,"wait for pending writes");
pause.release();await pipe;
check(log.join()==="1,2"&&!dest.locked&&!source.locked,"last chunk");
const writer=dest.getWriter();await writer.write(3);await writer.close();
check(log.join()==="1,2,3,end","remains open");
"#);
}

#[test]
fn destination_error_rejects_with_a_failed_cancellation_reason() {
    run(r#"
const sinkError={},cancelError={};
let reason;
const source=new ReadableStream({cancel(e){reason=e;throw cancelError}});
const dest=new WritableStream({start(c){c.error(sinkError)}});
await rejects(source.pipeTo(dest),cancelError);
check(reason===sinkError&&!dest.locked&&!source.locked,"cancel overrides failure");
"#);
}

#[test]
fn abort_starts_both_cleanup_steps_and_propagates_the_first_failure() {
    run(r#"
const events=[],abortError={},cancelError={},controller=new AbortController();
const source=new ReadableStream({cancel(){events.push("cancel");throw cancelError}});
const sink=new WritableStream({abort(){events.push("abort");throw abortError}});
const pipe=source.pipeTo(sink,{signal:controller.signal});
controller.abort(1);
await rejects(pipe,abortError);
check(events.join()==="abort,cancel"&&!source.locked&&!sink.locked,"both cleaned up");
"#);
}

#[test]
fn a_failed_final_write_rejects_even_when_close_is_prevented() {
    run(r#"
for(const preventClose of [false,true]){
    const failure={},data=new ReadableStream({start(c){c.enqueue("last");c.close()}});
    const sink=new WritableStream({async write(){await 0;throw failure}},{highWaterMark:2});
    await rejects(data.pipeTo(sink,{preventClose}),failure);
    check(!data.locked&&!sink.locked,"released");
}
"#);
}

#[test]
fn abort_during_backpressure_can_leave_both_endpoints_reusable() {
    run(r#"
const ac=new AbortController(),seen=[];
let input;
const source=new ReadableStream({start(c){input=c}},{highWaterMark:0});
const sink=new WritableStream({write(v){seen.push(v)}},{highWaterMark:0});
const pipe=source.pipeTo(sink,{signal:ac.signal,preventCancel:true,preventAbort:true});
input.enqueue(9);ac.abort(17);
await rejects(pipe,17);
const reader=source.getReader(),writer=sink.getWriter();
await writer.write((await reader.read()).value);
check(seen.join()==="9","queued chunk survives interruption");
await reader.cancel();await writer.close();
"#);
}

#[test]
fn a_pipe_never_publishes_private_read_results_or_uses_public_lock_getters() {
    run(r#"
const values=[];
let traps=0;
const trap=()=>{traps++;throw Error("unexpected lock hook")};
for(const [ctor,key] of [[ReadableStreamDefaultReader,"closed"],[WritableStreamDefaultWriter,"ready"],
        [WritableStreamDefaultWriter,"closed"],[WritableStreamDefaultWriter,"desiredSize"]])
    Object.defineProperty(ctor.prototype,key,{get:trap});
const src=new ReadableStream({start(c){c.enqueue(1);c.enqueue(2);c.close()}});
const dst=new WritableStream({write(v){values.push(v)}});
Object.defineProperty(Object.prototype,"then",{configurable:true,get(){
    if(Object.hasOwn(this,"done")&&Object.hasOwn(this,"value"))trap();
}});
try{await src.pipeTo(dst)}finally{delete Object.prototype.then}
check(!traps&&values.join()==="1,2","internal promises");
"#);
}

#[test]
fn pipe_respects_the_backing_store_limit_even_for_direct_handoffs() {
    run(r#"
let cancelled,calls=0;
const source=new ReadableStream({
    pull(c){c.enqueue(new Uint8Array(new ArrayBuffer(2097153),0,1))},
    cancel(reason){cancelled=reason}
},{highWaterMark:0});
const dest=new WritableStream({write(){calls++}},{highWaterMark:4,size(){return 0}});
let failure;
try{await source.pipeTo(dest)}catch(e){failure=e}
check(failure?.name==="QuotaExceededError"&&cancelled===failure&&calls===0,"full backing buffer");
check(!source.locked&&!dest.locked,"released on quota");
"#);
}

#[test]
fn cancelling_one_tee_branch_waits_for_the_other_and_adopts_source_failure() {
    run(r#"
for(const type of [undefined,"bytes"]){
    const reason={},failure={};
    let sent,done=false;
    const source=new ReadableStream({type,cancel(reasons){sent=reasons;throw failure}});
    const [a,b]=source.tee();
    const first=a.cancel(reason);
    const checked=rejects(first,failure).then(()=>{done=true});
    await 0;await 0;await 0;
    check(!done&&!sent,"must wait for both branches");
    await rejects(b.cancel(2),failure);
    await checked;
    check(done&&sent[0]===reason&&sent[1]===2,"reasons in branch order");
}
"#);
}

#[test]
fn cancelling_a_tee_branch_observes_idle_source_completion_and_errors() {
    run(r#"
for(const failed of [false,true]){
    const failure={};
    let controller;
    const [a,b]=new ReadableStream({type:"bytes",start(c){controller=c}}).tee();
    const cancelled=a.cancel();
    if(failed)controller.error(failure);else controller.close();
    const r=b.getReader();
    if(failed)await rejects(r.closed,failure);else check((await r.read()).done,"closed branch");
    await cancelled;
}
"#);
}

#[test]
fn piping_through_a_tee_keeps_internal_read_records_private() {
    run(r#"
const [a,b]=new ReadableStream({start(c){c.enqueue("ok");c.close()}}).tee();
let traps=0,value;
const out=new WritableStream({write(chunk){value=chunk}});
Object.defineProperty(Object.prototype,"then",{configurable:true,get(){traps++}});
try{await a.pipeTo(out)}finally{delete Object.prototype.then}
check(!traps&&value==="ok","private records");
check((await b.getReader().read()).value==="ok","last chunk retained");
"#);
}

#[test]
fn iterator_return_serializes_with_reads_and_releases_before_cancel_settles() {
    run(r#"
const pending=gate(),started=gate();
const stream=new ReadableStream({cancel(){started.release();return pending.promise}});
const it=stream.values();
const end=it.return(7);
await started.promise;
check(!stream.locked,"cancel must not hold the lock");
pending.release();
check((await end).value===7,"reason");
const source=new ReadableStream({start(c){c.enqueue(1);c.enqueue(2);c.close()}});
const iter=source.values({preventCancel:true});
const one=iter.next(),stop=iter.return("stop"),late=iter.next();
check((await one).value===1&&(await stop).done&&(await late).done,"order");
check((await source.getReader().read()).value===2,"preventCancel");
"#);
}

#[test]
fn iterator_releases_on_error_and_bounds_pending_operations() {
    run(r#"
let ctrl;
const source=new ReadableStream({start(c){ctrl=c}}),it=source.values();
const reason=new Error("failed");
const first=it.next(),last=it.next();
ctrl.error(reason);
await rejects(first,reason);
check((await last).done&&!source.locked,"failed read cleanup");
const blocked=new ReadableStream(),reader=blocked.values();
for(let i=0;i<1024;i++)reader.next();
let message;
try{await reader.next()}catch(e){message=e.name}
check(message==="QuotaExceededError","queue cap");
"#);
}
