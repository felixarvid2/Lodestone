//! Document-independent globals in both kinds of JS context.
use lode_js::{JsContext, Limits, Value};
fn check(src: &str, expected: &str) {
    let mut js = JsContext::new(Limits {
        loop_iteration_limit: 2_000_000,
        ..Limits::default()
    });
    assert_eq!(js.eval(src), Ok(Value::String(expected.into())), "{src}");
}

#[test]
fn decoder_reads_the_actual_view_after_options_and_flushes_on_detach() {
    check(
        r#"
        const out=[];
        const d=new TextDecoder();
        const bytes=new Uint8Array([0x61,0x62,0x63]);
        const view=new DataView(bytes.buffer,1,1);
        for(const name of ["buffer","byteLength","byteOffset"]){
            Object.defineProperty(view,name,{get(){throw Error("own "+name)}});
            Object.defineProperty(DataView.prototype,name,{get(){throw Error("proto "+name)}});
        }
        out.push(d.decode(view,{get stream(){bytes[1]=0x64;return false}}));
        for(const kind of ["buffer","typed","view"]){
            const buffer=new ArrayBuffer(8);
            const v=kind==="buffer"?buffer:kind==="typed"?new Uint8Array(buffer):new DataView(buffer);
            d.decode(new Uint8Array([0xc3]),{stream:true});
            out.push(d.decode(v,{get stream(){buffer.transfer(0);return false}}));
        }
        for(const ctor of [TextEncoder,TextDecoder]){
            out.push(Object.getOwnPropertyDescriptor(ctor.prototype,"encoding").get.name);
        }
        out.join("|")
        "#,
        "d|�|�|�|get encoding|get encoding",
    );
}

#[test]
fn base64_is_forgiving_about_padding_and_trailing_bits_but_not_invalid_bytes() {
    check(
        r#"
        const out = [btoa('\x00\xff'), atob(' Y \tR \n'), atob('////').charCodeAt(1)];
        for(const v of ['YQ=', 'Y===', '_A','a','!!','\u00a0YQ==']) {
            try {atob(v)} catch(e) {out.push(e.name==='InvalidCharacterError' && e.code===5 && e instanceof DOMException)}
        }
        try {btoa('€')} catch(e) {out.push(e.name)}
        out.join('|')
    "#,
        "AP8=|a|255|true|true|true|true|true|true|InvalidCharacterError",
    );
}

#[test]
fn utf8_and_encode_into_count_utf16_units_and_never_split_a_scalar() {
    check(
        r#"
        let enc = new TextEncoder(), out = new Uint8Array(8).fill(42);
        let a = enc.encodeInto('å😀.',out.subarray(1,6));
        let b = enc.encodeInto('😀!',out.subarray(3,7));
        [enc.encoding,enc.encode().length,enc.encode('\ud800').join(),a.read,a.written,b.read,b.written,out.join()].join('|')
    "#,
        "utf-8|0|239,191,189|1|2|2|4|42,195,165,240,159,152,128,42",
    );
}

#[test]
fn streaming_boms_views_fatal_and_reset() {
    check(
        r#"
        const d=new TextDecoder('utf8',{fatal:true}), bytes=new Uint8Array([0,239,187,191,65,66]);
        let out=[d.encoding,d.fatal,d.ignoreBOM,d.decode(new DataView(bytes.buffer,1,2),{stream:true}),d.decode(bytes.subarray(3,5))];
        out.push(new TextDecoder('utf8',{ignoreBOM:true}).decode(bytes.subarray(1)).charCodeAt(0));
        try {d.decode(new Uint8Array([0xc3]))} catch(e){out.push(e.name)}
        out.push(d.decode(new Uint8Array([65]).buffer));
        for (const label of ['replacement','bogus']) {try {new TextDecoder(label)}catch(e){out.push(e.name)}}
        out.join('|')
    "#,
        "utf-8|true|false||A|65279|TypeError|A|RangeError|RangeError",
    );
}

#[test]
fn legacy_labels_and_split_multibyte_input() {
    check(
        r#"
        const w=new TextDecoder('  Latin1  '), j=new TextDecoder('shift_jis');
        [w.encoding,w.decode(new Uint8Array([128,229])),j.decode(new Uint8Array([0x82]),{stream:true}),
         j.decode(new Uint8Array([0xa0])),new TextDecoder('utf-16le').decode(new Uint8Array([65,0]))].join('|')
    "#,
        "windows-1252|€å||あ|A",
    );
}

#[test]
fn url_parts_and_params_are_live_in_both_directions() {
    check(
        r#"
        const u=new URL('../p?z=~&a=b+c&a=d#f','https://user:pw@EXAMPLE.org:443/a/b');
        const p=u.searchParams, results=[u.origin,u.pathname,u.hash,p.getAll('a').join(':')];
        p.sort(); results.push(u.search);
        u.search='?a=12'; p.append('x y','&'); results.push(p===u.searchParams,u.href);
        u.href='https://a.org/?new=1'; u.port=8080; u.hash='hi you';
        results.push(p.size,p.get('new'),String(u),URL.canParse('/p'),URL.canParse('/p',u),URL.parse('bad'));
        results.join('|')
    "#,
        "https://example.org|/p|#f|b c:d|?a=b+c&a=d&z=%7E|true|https://user:pw@example.org/p?a=12&x+y=%26#f|1|1|https://a.org:8080/?new=1#hi%20you|false|true|",
    );
}

#[test]
fn url_accessors_and_the_default_iterator_have_web_idl_descriptors() {
    check(
        r#"
        const desc = Object.getOwnPropertyDescriptor;
        const href = desc(URL.prototype, "href");
        const origin = desc(URL.prototype, "origin");
        const params = URLSearchParams.prototype, it = desc(params, Symbol.iterator);
        [href.get.name, href.get.length, href.set.name, href.set.length,
         origin.get.name, origin.set === undefined, desc(params, "size").get.name,
         it.value === params.entries, it.enumerable, it.writable, it.configurable].join("|")
        "#,
        "get href|0|set href|1|get origin|true|get size|true|false|true|true",
    );
}

#[test]
fn url_params_enumerate_dom_exception_constants_in_idl_order() {
    check(
        r#"
        const values = new URLSearchParams(DOMException);
        const proto = Object.keys(DOMException.prototype).filter(key => key.endsWith("_ERR"));
        let brand;
        try { new URLSearchParams(DOMException.prototype) } catch(e) { brand = e.name }
        [values.size, [...values].every(([key, n], i) => key === proto[i] && n === String(i + 1)),
         values.get("DOMSTRING_SIZE_ERR"), values.get("NO_DATA_ALLOWED_ERR"),
         values.get("VALIDATION_ERR"), brand,
         ["", "DOMStringSizeError", "NoDataAllowedError", "ValidationError"].every(
             name => new DOMException("", name).code === 0)].join("|")
        "#,
        "25|true|2|6|16|TypeError|true",
    );
}

#[test]
fn params_iterate_live_and_accept_sequences_and_records() {
    check(
        r#"
        const p=new URLSearchParams([['a','1'],['a','2'],['b','3']]);
        let result=[]; p.forEach((v,k)=>{result.push(k+v);if(v==='1')p.append('c','4')});
        p.delete('a','1');p.set('b','T');result.push(p.has('a','2'),[...p.values()].join(),[...p.keys()].join(),[...p].join(';'));
        result.push(new URLSearchParams({abc:42,foo:'é +'}).toString());
        try {new URLSearchParams([['a']])} catch(e){result.push(e.name)}
        result.join('|')
    "#,
        "a1|a2|b3|c4|true|2,T,4|a,b,c|a,2;b,T;c,4|abc=42&foo=%C3%A9+%2B|TypeError",
    );
}

#[test]
fn clone_copies_graphs_and_rejects_non_data_and_transfer() {
    check(
        r#"
        let a={x:1}, m=[a,,a];a.self=m;
        let c=structuredClone(m,{transfer:[]});c[0].x=2;
        const out=[a.x,c[0]===c[2],c[0].self===c,1 in c,c.length];
        for (const v of [()=>{}, Symbol('a'),new URL('https://a/'),new WeakMap()]){
            try{structuredClone(v)}catch(e){out.push(e.name)}
        }
        try{structuredClone({}, {transfer:[{}]})} catch(e){out.push(e.name)}
        out.join('|')
    "#,
        "1|true|true|false|3|DataCloneError|DataCloneError|DataCloneError|DataCloneError|DataCloneError",
    );
}

#[test]
fn structured_clone_transfers_buffers_all_or_none() {
    check(
        r#"
        const out=[], a=new Uint8Array([1,2]), b=new ArrayBuffer(3), unused=new ArrayBuffer(5);
        const c=structuredClone({a,b},{transfer:[a.buffer,b,unused]});
        out.push(c.a.join(),c.b.byteLength,a.length,b.detached,unused.detached);
        const d=new ArrayBuffer(4), e=new ArrayBuffer(6);
        const fails=(v,transfer)=>{try{structuredClone(v,{transfer})}catch(x){out.push(x.name)}};
        fails(1,[d,d]); fails(1,[d,b]); fails(1,[d,{}]); fails(()=>1,[d]);
        // A getter detaches one of the buffers while the message is copied.
        fails({get x(){e.transfer();return 1}},[d,e]);
        fails(1,Array.from({length:17},()=>new ArrayBuffer(1)));
        out.push(d.byteLength);
        out.join('|')
    "#,
        "1,2|3|0|true|true|DataCloneError|DataCloneError|DataCloneError|DataCloneError|DataCloneError|QuotaExceededError|4",
    );
}

#[test]
fn caps_do_not_commit_partial_changes() {
    check(
        r#"
        const u=new URL('https://a.test/?x=ok'), p=u.searchParams;
        const out=[];
        for (const f of [()=>p.append('b','%'.repeat(8000)),()=>u.search='x'.repeat(20000),()=>new TextEncoder().encode('x'.repeat(16777217)),()=>structuredClone('x'.repeat(8388608))]){
            try{f()}catch(e){out.push(e.name)}
        }
        out.push(u.href,String(p));out.join('|')
    "#,
        "RangeError|RangeError|RangeError|QuotaExceededError|https://a.test/?x=ok|x=ok",
    );
}

#[test]
fn crypto_integer_views_uuid_shape_and_byte_quota() {
    check(
        r#"
        const a = new Uint32Array(16386).fill(42), part = a.subarray(1,16385);
        const out=[crypto.getRandomValues(part)===part,a[0],a[16385],
          /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(crypto.randomUUID())];
        for (const bad of [a,new Float32Array(2),new DataView(a.buffer)]) {
          try {crypto.getRandomValues(bad)} catch(e) {out.push(e.name)}
        }
        out.push(crypto.getRandomValues(new BigInt64Array(0)).length);
        out.join(',')
    "#,
        "true,42,42,true,QuotaExceededError,TypeMismatchError,TypeMismatchError,0",
    );
}

#[test]
fn clone_builtins_preserves_shared_buffers_cycles_and_file_identity() {
    check(
        r#"
    let a=new Uint16Array([5,12,44]), b=new DataView(a.buffer,2,2);
    const m=new Map(), s=new Set([m]),f=new File(["é"],"f",{type:"A/B",lastModified:9});
    const e=new TypeError("no",{cause:m});
    m.set(m,s);
    let r=/hi/ig;r.lastIndex=42;
    const c=structuredClone({m,s,a,b,e,r,f,g:f,d:new Date(82),boxed:Object(42n),n:8n});
    a[1]=0;
    [c.m.get(c.m)===c.s,c.s.has(c.m),c.a.buffer===c.b.buffer,c.a[1],c.b.byteOffset,
        c.e instanceof TypeError,c.e.message,c.e.cause===c.m,c.r.flags,c.r.lastIndex,c.d.getTime(),
        c.f===c.g,c.f!==f,c.f.size,c.f.name,c.f.type,c.f.lastModified,c.boxed.valueOf()===42n,c.n].join("|")
    "#,
        "true|true|true|12|2|true|no|true|gi|0|82|true|true|2|f|a/b|9|true|8",
    );
}

/// What an object is goes by the data it holds, not by its prototype.
#[test]
fn clone_sees_through_subclasses_and_changed_prototypes() {
    check(
        r#"
    const out=[], copy=v=>{try{return structuredClone(v)}catch(e){return {failed:e.name}}};
    class MyError extends RangeError{constructor(m){super(m);this.name="MyError";this.code=7}}
    const e=copy(new MyError("m"));
    out.push(e.constructor===Error,e.message,e.name,"code" in e,/clone|eval|:/.test(e.stack)&&typeof e.stack);
    const named=new Error("n",{cause:1});named.name="TypeError";
    const n=copy(named);out.push(n instanceof TypeError,n.cause,n.stack===named.stack);
    class M extends Map{} class L extends Array{} class U extends Uint8Array{}
    const m=copy(new M([[1,2]])),l=copy(L.of(1,2)),u=copy(new U([3,4]));
    out.push(m.constructor===Map&&m.get(1),l.constructor===Array&&l.length,u.constructor===Uint8Array&&u[1]);
    const d=Object.setPrototypeOf(new Date(5),null);out.push(copy(d).getTime());
    out.push(JSON.stringify(copy(Object.setPrototypeOf({a:1},Map.prototype))),copy(Object.create(Error.prototype)).constructor===Object);
    const x=copy(new DOMException("why","AbortError"));out.push(x instanceof DOMException,x.name,x.message,x.code);
    class P{constructor(){this.y=1}get z(){return 2}} const p=copy(new P());out.push(p.constructor===Object,JSON.stringify(p));
    out.push(copy(Object.create(null)).constructor===Object,copy(Object("s")).length);
    for(const v of [Promise.resolve(),new WeakSet(),new Proxy({},{}),new URL("https://a/"),new TextEncoder(),RegExp.prototype])
        out.push(copy(v).failed);
    out.join("|")
    "#,
        "true|m|Error|false|string|true|1|true|2|2|4|5|{\"a\":1}|true|true|AbortError|why|20|\
            true|{\"y\":1}|true|1|DataCloneError|DataCloneError|DataCloneError|DataCloneError|DataCloneError|",
    );
}

#[test]
fn a_clone_reads_accessors_once_in_key_order() {
    check(
        r#"
    const log=[], o={a:1,get b(){log.push("b");delete this.c;return {n:2}},get c(){log.push("c")},
        get d(){log.push("d");return this.a}};
    Object.defineProperty(o,"hidden",{get(){log.push("hidden")}});
    const c=structuredClone(o);
    let thrown;
    try{structuredClone({get x(){throw new RangeError("mine")}})}catch(e){thrown=e.message}
    [JSON.stringify(c),log.join(""),Object.getOwnPropertyDescriptor(c,"b").value.n,thrown].join("|")
    "#,
        r#"{"a":1,"b":{"n":2},"d":1}|bd|2|mine"#,
    );
}

#[test]
fn clone_limits_are_shared_by_containers() {
    check(
        r#"
    let n={},out=[];
    for(let i=0;i<65;i++)n=new Set([n]);
    for(const v of [n,new Uint8Array(16777217),new Map([[1,()=>1]])]){
        try{structuredClone(v)}catch(e){out.push(e.name)}
    }
    out.join()
    "#,
        "QuotaExceededError,QuotaExceededError,DataCloneError",
    );
}

#[test]
fn parameter_records_and_live_iteration_do_not_expose_work_arrays() {
    check(
        r#"
        let calls=0;
        function replaced(){calls++;throw Error("internal iterator")}
        const iter=Symbol.iterator, entries=URLSearchParams.prototype.entries;
        entries.prototype[iter]=replaced;
        entries.prototype.next=replaced;
        Object.defineProperty(Array.prototype,iter,{value:replaced});
        Object.defineProperty(Array.prototype,"0",{set:replaced,configurable:true});
        const p=new URLSearchParams({a:"1",b:"2",c:"3"});
        let seen="";
        p.forEach(function(v,k,obj){
           if(this!==p||obj!==p)throw Error("receiver");
           seen+=k+v;
           if(k==="a"){p.delete("b");p.append("z","4")}
        },p);
        const keys=p.keys(),values=p.values();
        const first=keys.next().value+values.next().value;
        p.set("c","5");
        seen+":"+first+":"+keys.next().value+values.next().value+":"+calls
    "#,
        "a1c3z4:a1:c5:0",
    );
}

#[test]
fn parameter_sequence_still_uses_and_closes_the_callers_iterators() {
    check(
        r#"
        let outer=0,inner=0;
        const invalid={
            *[Symbol.iterator](){try{yield "1";yield "2";yield "3"}finally{inner++}}
        };
        const init={*[Symbol.iterator](){try{yield invalid}finally{outer++}}};
        let error;
        try{new URLSearchParams(init)}catch(e){error=e.name}
        error+":"+outer+":"+inner
    "#,
        "TypeError:1:1",
    );
}

#[test]
fn parameter_append_checks_receiver_and_required_arity_before_converting() {
    check(
        r#"
        const p=new URLSearchParams("x=1"), log=[];
        const arg={toString(){log.push("converted");return "x"}};
        for(const key of ["get","set","append","has","getAll","delete"]){
            try{p[key].call({},arg,arg)}catch(e){log.push(e.name)}
        }
        for(const key of ["append","set"]){
            try{p[key](arg)}catch(e){log.push(e.name)}
        }
        [log.length,log.every(x=>x==="TypeError"),String(p)].join()
    "#,
        "8,true,x=1",
    );
}

#[test]
fn parameter_append_is_live_and_atomic_through_reentrant_writes_and_url_resets() {
    check(
        r#"
        const u=new URL("https://e.test/?q=%20&x=~#t"),p=u.searchParams, out=[];
        p.append("a+b","&");out.push(u.search);
        p.append({toString(){u.search="?z=%20";return "q"}},{toString(){p.append("x","💚");return "z"}});
        out.push(u.search);
        p.set("q","1");p.sort();p.append("","");out.push(u.search);
        p.delete("");p.delete("z");p.delete("q");p.delete("x");p.append("a","b");
        out.push(u.href);
        u.href="https://example.org/path?#new";p.append("c","d");
        out.push(u.href);
        const linked=String(p);
        try{p.append("huge","é".repeat(2800))}catch(e){out.push(e.name)}
        out.push(String(p)===linked,p===u.searchParams,u.href);
        out.join("|")
    "#,
        "?q=+&x=%7E&a%2Bb=%26|?z=+&x=%F0%9F%92%9A&q=z|?q=1&x=%F0%9F%92%9A&z=+&=|https://e.test/?a=b#t|https://example.org/path?c=d#new|RangeError|true|true|https://example.org/path?c=d#new",
    );
}

#[test]
fn parameter_append_honors_exact_encoded_and_linked_limits_with_fragments() {
    check(
        r#"
        const result=[];
        for (const u of [null,new URL("https://a.test/x#f")]){
            const p=u?u.searchParams:new URLSearchParams();
            p.append("x","é");
            const remaining=16384-(u?u.href:String(p)).length-3;
            p.append("y","a".repeat(remaining));
            const before=u?u.href:String(p);
            try{p.append("","")}catch(e){result.push(e.name)}
            result.push(before.length,before===(u?u.href:String(p)),p.size);
            p.delete("y");p.append("z","~");
            result.push(String(p),u?.hash);
        }
        result.join("|")
    "#,
        "RangeError|16384|true|2|x=%C3%A9&z=%7E||RangeError|16384|true|2|x=%C3%A9&z=%7E|#f",
    );
}

#[test]
fn parameter_append_at_the_pair_limit_retains_values_and_can_recover() {
    check(
        r#"
        const u=new URL("https://a.test/?q=0#tail"), p=u.searchParams;
        for(let i=1;i<2048;i++)p.append("q",String(i));
        let failure;
        try{p.append("q","overflow")}catch(e){failure=e.name}
        const before=p.size;
        p.delete("q","3");p.append("q","end");
        [before,failure,p.size,p.getAll("q")[2047],u.href.endsWith("&q=end#tail")].join()
    "#,
        "2048,RangeError,2048,end,true",
    );
}

#[test]
fn sort_with_a_comparator_that_is_no_total_order_does_not_panic() {
    let mut c = lode_js::JsContext::new(lode_js::Limits::default());
    // Shuffles and comparators that return booleans are common on the web: the order is
    // implementation-defined, but the call must return.
    let r = c.eval(
        "var a = []; for (var i = 0; i < 300; i++) a.push(i);\
         for (var k = 0; k < 40; k++) a.sort(function () { return Math.random() - 0.5; });\
         var b = a.slice(); b.sort(function (x, y) { return x < y; });\
         var t = new Float64Array(a); t.sort(function () { return Math.random() - 0.5; });\
         a.length + b.length + t.length",
    );
    assert_eq!(r, Ok(lode_js::Value::Number(900.0)));
}

#[test]
fn a_sort_that_never_ends_stops_at_the_deadline() {
    for sort in ["a.sort(f)", "a.toSorted(f)", "new Float64Array(a).sort(f)"] {
        let mut c = lode_js::JsContext::new(lode_js::Limits {
            deadline: Some(std::time::Duration::from_millis(100)),
            ..Default::default()
        });
        let start = std::time::Instant::now();
        let r = c.eval(&format!(
            "const a = Array.from({{length: 100000}}, (_, i) => i * 7919 % 100003);\
             const f = (x, y) => x - y; for (;;) {sort}"
        ));
        assert!(
            matches!(r, Err(lode_js::JsError::DeadlineExceeded)),
            "{sort}: {r:?}"
        );
        assert!(start.elapsed().as_secs() < 20, "{sort}");
    }
}

#[test]
fn parameter_records_convert_scalar_keys_and_observe_enumerability_in_order() {
    check(
        r#"
        const record={"\ud800":1,b:2,"\ud801":3};
        const sequence=[["\ud800",1],["\ud801",3]];
        const o={get a(){delete this.b;return 1},b:2};
        const hidden=Symbol(),visible=Symbol();
        Object.defineProperty(o,hidden,{value:3});
        let err="",read=false;
        try{new URLSearchParams({get [visible](){read=true}})}catch(e){err=e.name}
        [new URLSearchParams(record),new URLSearchParams(sequence),new URLSearchParams(o),err,read].join("|")
        "#,
        "%EF%BF%BD=3&b=2|%EF%BF%BD=1&%EF%BF%BD=3|a=1|TypeError|false",
    )
}

#[test]
fn parameter_iterators_check_brands_at_creation_and_stay_finished() {
    check(
        r#"
        const u=new URL("https://a.test/?x=1&y=2"),p=u.searchParams,k=p.keys();
        const show=v=>Object.prototype.toString.call(v);
        let errs=0;
        for(const m of [p.entries,p.keys,p.values,k.next])try{m.call({})}catch(e){errs+=e instanceof TypeError}
        const first=k.next().value;
        u.search="?x=4&z=5";
        const second=k.next().value,done=k.next().done;
        p.append("a",6);
        [show(u),show(p),show(k),errs,first,second,done,k.next().done,
         k[Symbol.iterator]()===k,p.entries===p[Symbol.iterator],[...p.values()].join()].join("|")
        "#,
        "[object URL]|[object URLSearchParams]|[object URLSearchParams Iterator]|4|x|z|true|true|true|true|4,5,6",
    )
}

#[test]
fn opaque_url_spaces_survive_suffix_changes_on_all_parse_paths() {
    check(
        r##"
        const u=new URL("data:hello \t  ?x=1#hi"),p=u.searchParams;
        const out=[u.pathname];
        p.delete("x");u.hash="";out.push(u.href);
        u.href="a:b #x";u.hash="";out.push(u.href,p===u.searchParams);
        const v=URL.parse("#f","sc:s ?x");v.search="";out.push(v.href);
        out.push(new URL("data:t%20#").href);
        out.join("|")
        "##,
        "hello  %20|data:hello  %20|a:b%20|true|sc:s%20#f|data:t%20#",
    )
}

#[test]
fn relative_slashes_and_path_setters_preserve_url_record_boundaries() {
    check(
        r#"
        const base="foo://example.org/a/b",u=new URL("other:/a?q#t"),out=[];
        out.push(new URL("\\/c",base).href,new URL("/\\c",base).href);
        out.push(new URL("///x.test/../a","http://a.test").href);
        u.pathname="//x";
        out.push(u.href,u.pathname,u.host,new URL(u.href).host);
        u.hostname="h";out.push(u.href,u.pathname);
        const v=new URL("a:/.//b");v.pathname="c#d?";out.push(v.href,v.pathname);
        const e=new URL("a:///foo");e.pathname="";out.push(e.href);
        const port=new URL("https://a:700");port.port="\r\n\t";out.push(port.port);
        port.port="";out.push(port.port);
        out.join("|")
        "#,
        r"foo://example.org/a/\/c|foo://example.org/\c|http://x.test/a|other:/.//x?q#t|//x|||other://h//x?q#t|//x|a:/c%23d%3F|/c%23d%3F|a://|700|",
    )
}

#[test]
fn url_setters_filter_ascii_tabs_and_invalid_authorities_are_atomic() {
    check(
        r#"
        const u=new URL("other:/old?x=1#f"),p=u.searchParams;
        u.pathname="\n\t/new";
        let e="";
        try{u.href="other://@/"}catch(err){e=err.name}
        const out=[u.href,p.get("x"),e,URL.canParse("//@","other:/"),URL.parse("other://@",u)===null];
        const web=new URL("https://example.test/a");web.pathname="\t\\ok";
        out.push(web.href,new URL("a://host/@").pathname);
        out.join("|")
        "#,
        "other:/new?x=1#f|1|TypeError|false|true|https://example.test/ok|/@",
    )
}

#[test]
fn file_urls_preserve_empty_segments_drives_and_inherited_hosts() {
    check(
        r###"
        const base="file://files/D:/dir/path?old#x";
        for(const [input,expected] of [
            ["/","file://files/D:/"],
            ["c|","file://files/c:"],
            ["file:C:/x","file://files/C:/x"],
            ["/a|/../x","file://files/a:/x"],
            ["//c|/dir","file:///c:/dir"],
            ["file:///w|/m","file:///w:/m"],
            ["file://localhost//a//../..//foo","file://///foo"],
            ["\\\\localhost\\\\pig","file:////pig"],
            ["file://spider///","file://spider///"],
            ["file://[::1]/D:/%2e%2e/x","file://[::1]/D:/x"],
            ["file:///%43%7C/dir","file:///%43%7C/dir"],
            ["#n","file://files/D:/dir/path?old#n"],
            ["?q","file://files/D:/dir/path?q"],
        ]) {
            const u=new URL(input,base);
            if(u.href!==expected||URL.parse(input,base).href!==expected||!URL.canParse(input,base))
                throw Error(input+" became "+u.href);
        }
        const u=new URL("file://files/a?x=1#h"),p=u.searchParams;
        u.pathname="//monkey/..//"; p.append("a","b c");
        const out=[u.pathname,u.href,u.origin,new URL("z",u).href];
        u.pathname="C|\\c?d#"; out.push(u.href,p===u.searchParams);
        out.join("|")
        "###,
        "///|file://files///?x=1&a=b+c#h|null|file://files///z|file://files/C:/c%3Fd%23?x=1&a=b+c#h|true",
    );
}

#[test]
fn ordinary_path_shortening_never_protects_a_drive_letter() {
    check(
        r#"
        const a=new URL("..","abc://x/y/z/C:/");
        const b=new URL("https://x/d/C:/%2e%2E/file");
        const c=new URL("http:C:/","http://host/x/");
        a.pathname="/a/C|/../";
        [new URL("..","abc://x/y/z/C:/"),a,b,c,new URL("..","file://x/y/C:/")].join("|")
        "#,
        "abc://x/y/z/|abc://x/a/|https://x/d/file|http://host/x/C:/|file://x/y/",
    );
}

#[test]
fn ascii_domains_survive_url_edits_without_relaxing_host_delimiters() {
    check(
        r###"
        const u=new URL("https://user:p@a.XN--pokxncvks:8443/path?q=1#z"),p=u.searchParams;
        const out=[u.hostname,u.host,u.origin,u.toJSON(),new URL("../a",u).href];
        u.host="%78N--:9090";p.set("q","a b");out.push(u.href,u.origin);
        u.hostname="f.Xn--";out.push(u.hostname,u.port);
        for (const bad of ["xn--%40x","xn--%2fx","xn--%3fx","xn--%23x","xn--%3ax",
                           "xn--%252f","xn--%00","xn--.123","xn--%5cx","xn--%7cx","xn--%ff"]){
            const before=u.href, input="https://"+bad+"/";
            u.hostname=bad;
            if(u.href!==before||URL.canParse(input)||URL.parse(input)!==null)throw Error(bad);
        }
        u.host="example.org";out.push(u.host);
        u.href="file://xn--//a";out.push(u.href,u.origin,p===u.searchParams);
        out.push(URL.canParse("file://invalid /a"),new URL("https:abc:xyz","https://xn--/d").href);
        out.join("|")
        "###,
        "a.xn--pokxncvks|a.xn--pokxncvks:8443|https://a.xn--pokxncvks:8443|https://user:p@a.xn--pokxncvks:8443/path?q=1#z|https://user:p@a.xn--pokxncvks:8443/a|https://user:p@xn--:9090/path?q=a+b#z|https://xn--:9090|f.xn--|9090|example.org:9090|file://xn--//a|null|true|false|https://xn--/abc:xyz",
    );
}

#[test]
fn file_path_slashes_count_towards_the_url_byte_limit() {
    check(
        r#"
        const u=new URL("file://xn--//x"),p=u.searchParams;
        p.set("a","b".repeat(16384-u.href.length-3));
        const before=u.href,errors=[];
        try{p.append("x","y")} catch(e){errors.push(e.name)}
        try{u.pathname="///x"} catch(e){errors.push(e.name)}
        [before.length,before===u.href,p.size,...errors].join("|")
        "#,
        "16384|true|1|RangeError|RangeError",
    );
}
