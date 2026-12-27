// The WebAssembly JavaScript interface (and its Web API). Modules, and what instances are made
// of, are native (mod.rs) and known here by handles and numbers.
(function(P,share,setup,allowed,bytesOf,compile,imports,exports,sections,instantiate,isWide,newMemory,bufferOf,growMemory,newTable,tableGet,tableSet,growTable,tableSize,newGlobal,importGlobal,globalGet,globalSet,newTag,newException,exceptionValues){
    "use strict";
    const def=P.defineProperty,str=P.String,has=P.weakMapGet,G=P.global,TypeErr=P.TypeError,Range=P.RangeError;
    const tag=P.toStringTag,floor=P.floor;
    const slot=new P.WeakMap();
    const fail=message=>{throw new TypeErr("WebAssembly."+message)};
    const get=(o,kind)=>{
        const s=typeof o==="object"&&o!==null?has(slot,o):undefined;
        if(!s||s.kind!==kind)fail(kind+": the receiver is not a WebAssembly."+kind);
        return s;
    };
    const put=(o,kind,value)=>{P.weakMapSet(slot,o,{__proto__:null,kind,value});return o};
    const push=(a,v)=>def(a,a.length,{__proto__:null,value:v,writable:true,configurable:true,enumerable:true});

    // CompileError, LinkError and RuntimeError are made like the language's own error classes.
    function errorClass(name){
        const C={[name]:function(message,options){
            const e=P.construct(P.Error,message===undefined?[]:[message],new.target||C);
            if(typeof options==="object"&&options!==null&&"cause" in options)
                def(e,"cause",{__proto__:null,value:options.cause,writable:true,configurable:true});
            return e;
        }}[name];
        def(C,"length",{__proto__:null,value:1,configurable:true});
        P.setPrototypeOf(C,P.Error);
        const p=P.create(P.Error.prototype,{__proto__:null,
            constructor:{__proto__:null,value:C,writable:true,configurable:true},
            name:{__proto__:null,value:name,writable:true,configurable:true},
            message:{__proto__:null,value:"",writable:true,configurable:true}});
        def(C,"prototype",{__proto__:null,value:p,writable:false});
        return C;
    }
    const errors={__proto__:null,CompileError:errorClass("CompileError"),LinkError:errorClass("LinkError"),RuntimeError:errorClass("RuntimeError")};
    setup((kind,message)=>new errors[kind](message),(value,n)=>{
        // Web IDL's sequence of any, of a known length.
        const list=[];
        for(const v of value)push(list,v);
        if(list.length!==n)fail("Function: the import must return "+n+" values");
        return list;
    },value=>P.bigintAsIntN(64,value),wrapped,keep,value=>{
        const s=typeof value==="object"&&value!==null?has(slot,value):undefined;
        return s&&s.kind==="Exception"?s.value:null;
    });
    // Script's objects for structs, arrays and exceptions, by the number of the reference. One that
    // script lost is no longer there, and its number may be for another by now.
    const objects=new P.Map();
    let most=1024;
    function wrapped(number){
        const known=P.mapGet(objects,number);
        return known&&P.weakRefDeref(known);
    }
    function keep(number,held,exception){
        const o=exception?put(P.create(Exception.prototype),"Exception",held):P.preventExtensions(held);
        if(P.mapSize(objects)>=most){
            P.mapForEach(objects,(known,key)=>{if(!P.weakRefDeref(known))P.mapDelete(objects,key)});
            most=P.mapSize(objects)*2+1024;
        }
        P.mapSet(objects,number,new P.WeakRef(o));
        return o;
    }

    // Web IDL's [EnforceRange] unsigned long.
    function size(value,what){
        const n=+value;
        if(n!==n||n===Infinity||n===-Infinity)fail(what+" must be a number");
        const i=n<0?-floor(-n):floor(n);
        if(i<0||i>4294967295)fail(what+" is out of range");
        return i+0;
    }
    function descriptor(value,kind){
        if(value===null||typeof value!=="object"&&typeof value!=="function")fail(kind+"(): the argument must be a descriptor");
        return value;
    }
    // The same for an address of 64 bits, which is a BigInt.
    function wideSize(value,what){
        const n=typeof value==="bigint"?value:P.bigintAsIntN(65536,value);
        if(n<0n||n>0xffffffffffffffffn)fail(what+" is out of range");
        return n;
    }
    const address=(s,value,what)=>isWide(s.kind==="Memory",s.value)?wideSize(value,what):size(value,what);
    // Whether a descriptor asks for 64-bit addresses.
    function wideOf(d,kind){
        const type=d.address===undefined?"i32":str(d.address);
        if(type!=="i32"&&type!=="i64")fail(kind+"(): 'address' must be 'i32' or 'i64'");
        return type==="i64";
    }
    function limits(d,kind,wide){
        const convert=wide?wideSize:size,most=wide?0x1000000000000n:65536;
        let initial=d.initial,maximum=d.maximum;
        const minimum=d.minimum;
        if(initial!==undefined&&minimum!==undefined)fail(kind+"(): 'initial' and 'minimum' cannot both be given");
        if(initial===undefined)initial=minimum;
        if(initial===undefined)fail(kind+"(): 'initial' is required");
        initial=convert(initial,kind+"(): 'initial'");
        if(maximum!==undefined)maximum=convert(maximum,kind+"(): 'maximum'");
        if(kind==="Memory"&&(initial>most||maximum>most))fail("Memory(): the size is above the limit");
        if(maximum<initial)throw new Range("WebAssembly."+kind+"(): 'maximum' is below 'initial'");
        return {__proto__:null,initial,maximum};
    }

    // One object for each memory, table, global and tag, whoever exports it.
    const known={__proto__:null,memory:{__proto__:null},table:{__proto__:null},global:{__proto__:null},tag:{__proto__:null}};
    const classes={__proto__:null};
    function wrap(kind,index){
        const old=known[kind][index];
        if(old)return old;
        const C=classes[kind];
        return known[kind][index]=put(P.create(C.prototype),C.name,index);
    }
    function register(kind,index,o){return known[kind][index]=put(o,classes[kind].name,index)}

    // The options of a module: what it is to have from the engine.
    function optionsOf(value,what){
        const o={__proto__:null,strings:false,constants:undefined};
        if(value===undefined||value===null)return o;
        if(typeof value!=="object"&&typeof value!=="function")fail(what+"(): the options must be an object");
        const builtins=value.builtins;
        if(builtins!==undefined){
            const list=sequence(builtins,what+"(): 'builtins'");
            for(let i=0;i<list.length;i++)if(str(list[i])==="js-string")o.strings=true;
        }
        const constants=value.importedStringConstants;
        if(constants!==undefined&&constants!==null)o.constants=str(constants);
        return o;
    }
    function build(bytes,what,options){
        if(!allowed())throw new errors.CompileError("WebAssembly."+what+"(): the Content Security Policy blocks compiling WebAssembly");
        const made=compile(bytes,options.strings,options.constants);
        if(typeof made==="string")throw new errors.CompileError("WebAssembly."+what+"(): "+made);
        return made;
    }
    // What a page may pass as bytes, looked at before anything is compiled.
    function source(value,what){
        if(!bytesOf(value,false))fail(what+"(): Argument 0 must be a buffer source");
        return value;
    }
    class Module{
        constructor(bytes){
            source(bytes,"Module");
            put(this,"Module",build(bytes,"Module",optionsOf(arguments[1],"Module")));
        }
        static imports(module){
            const list=imports(get(module,"Module").value),out=[];
            for(let i=0;i<list.length;i+=6)push(out,{module:list[i],name:list[i+1],kind:list[i+2]});
            return out;
        }
        static exports(module){
            const list=exports(get(module,"Module").value),out=[];
            for(let i=0;i<list.length;i+=2)push(out,{name:list[i],kind:list[i+1]});
            return out;
        }
        static customSections(module,name){
            const m=get(module,"Module").value;
            if(name===undefined)fail("Module.customSections(): Argument 1 is required");
            return sections(m,str(name));
        }
    }
    // Reads what the module imports, as `instantiate` takes it.
    function read(module,object){
        if(object!==undefined&&(object===null||typeof object!=="object"&&typeof object!=="function"))fail("Instance(): Argument 1 must be an object");
        const wanted=imports(module),given=[];
        if(wanted.length&&object===undefined)fail("Instance(): Imports argument must be present and must be an object");
        for(let i=0;i<wanted.length;i+=6){
            const from=wanted[i],name=wanted[i+1],kind=wanted[i+2];
            const where="WebAssembly.Instance(): Import #"+wanted[i+3]+" \""+from+"\"";
            const o=object[from];
            if(o===null||typeof o!=="object"&&typeof o!=="function")throw new TypeErr(where+": module is not an object or function");
            const v=o[name],bad=what=>{throw new errors.LinkError(where+" \""+name+"\": "+what)};
            const s=typeof v==="object"&&v!==null?has(slot,v):undefined;
            if(kind==="function"){
                if(typeof v!=="function")bad("function import requires a callable");
                push(given,v);
            }else if(kind==="global"){
                const mutable=wanted[i+4],type=wanted[i+5];
                if(s&&s.kind==="Global")push(given,s.value);
                else{
                    if(mutable)bad("imported mutable global must be a WebAssembly.Global object");
                    if(type==="i64"?typeof v!=="bigint":(type==="i32"||type==="f32"||type==="f64")&&typeof v!=="number")bad("global import must be a "+(type==="i64"?"BigInt":"number")+" or WebAssembly.Global object");
                    let made;
                    try{made=importGlobal(module,wanted[i+3],v)}catch(e){bad("global import is not of type "+type)}
                    push(given,made);
                }
            }else{
                const C=kind==="memory"?"Memory":kind==="tag"?"Tag":"Table";
                if(!s||s.kind!==C)bad(kind+" import must be a WebAssembly."+C+" object");
                push(given,s.value);
            }
        }
        return given;
    }
    // Links what was read. Returns the object of exports.
    function link(module,given){
        const made=instantiate(module,given),names=exports(module),out={__proto__:null};
        for(let i=0;i<made.length;i++){
            const kind=names[2*i+1];
            def(out,names[2*i],{__proto__:null,value:kind==="function"?made[i]:wrap(kind,made[i]),enumerable:true,writable:true,configurable:true});
        }
        return P.freeze(out);
    }
    class Instance{
        constructor(module){
            const handle=get(module,"Module").value;
            put(this,"Instance",link(handle,read(handle,arguments[1])));
        }
        get exports(){return get(this,"Instance").value}
    }
    class Memory{
        constructor(d){
            const wide=wideOf(descriptor(d,"Memory"),"Memory"),l=limits(d,"Memory",wide);
            if(d.shared)fail("Memory(): shared memories are not supported");
            const i=newMemory(l.initial,l.maximum,wide);
            if(i===undefined)throw new Range("WebAssembly.Memory(): could not allocate memory");
            register("memory",i,this);
        }
        grow(delta){
            const s=get(this,"Memory"),n=address(s,delta,"Memory.grow(): Argument 0");
            const before=growMemory(s.value,n);
            if(before===undefined)throw new Range("WebAssembly.Memory.grow(): Maximum memory size exceeded");
            return before;
        }
        get buffer(){return bufferOf(get(this,"Memory").value)}
    }
    const initial=(type,value,given)=>given?value:type==="externref"?undefined:null;
    class Table{
        constructor(d){
            const value=arguments[1];
            const wide=wideOf(descriptor(d,"Table"),"Table"),type=str(d.element);
            if(type!=="anyfunc"&&type!=="funcref"&&type!=="externref")fail("Table(): 'element' must be a WebAssembly reference type");
            const l=limits(d,"Table",wide);
            const i=newTable(type,initial(type,value,value!==undefined),l.initial,l.maximum,wide);
            if(i===undefined)throw new Range("WebAssembly.Table(): could not allocate the table");
            register("table",i,this);
        }
        get length(){return tableSize(get(this,"Table").value)}
        get(index){
            const s=get(this,"Table"),found=tableGet(s.value,address(s,index,"Table.get(): Argument 0"));
            if(found===undefined)throw new Range("WebAssembly.Table.get(): invalid address in the table");
            return found[0];
        }
        set(index){
            const s=get(this,"Table"),i=address(s,index,"Table.set(): Argument 0");
            if(!tableSet(s.value,i,arguments.length>1?arguments[1]:null))throw new Range("WebAssembly.Table.set(): invalid address in the table");
        }
        grow(delta){
            const value=arguments[1];
            const s=get(this,"Table"),n=address(s,delta,"Table.grow(): Argument 0");
            const before=growTable(s.value,n,value!==undefined?value:null);
            if(before===undefined)throw new Range("WebAssembly.Table.grow(): failed to grow the table");
            return before;
        }
    }
    class Global{
        constructor(d){
            const value=arguments[1];
            const mutable=!!descriptor(d,"Global").mutable,type=str(d.value);
            let v=value;
            if(type==="i32"||type==="f32"||type==="f64")v=v===undefined?0:v;
            else if(type==="i64")v=v===undefined?0n:v;
            else if(type==="v128")fail("Global(): a v128 has no value in JavaScript");
            else if(type==="anyfunc"||type==="funcref"||type==="externref")v=initial(type,v,arguments.length>1&&(v!==undefined||type==="externref"));
            else fail("Global(): 'value' must be a WebAssembly type");
            register("global",newGlobal(type,mutable,v),this);
        }
        valueOf(){return globalGet(get(this,"Global").value)}
        get value(){return globalGet(get(this,"Global").value)}
        set value(v){
            const s=get(this,"Global");
            if(!globalSet(s.value,v))fail("Global: Can't set the value of an immutable global.");
        }
    }
    // Web IDL's sequence.
    function sequence(value,what){
        const method=typeof value==="object"&&value!==null||typeof value==="function"?value[P.iterator]:undefined;
        if(method===undefined||method===null)fail(what+" must be a sequence");
        const list=[];
        for(const v of {__proto__:null,[P.iterator]:()=>P.reflectApply(method,value,[])})push(list,v);
        return list;
    }
    class Tag{
        constructor(d){
            const given=descriptor(d,"Tag").parameters;
            if(given===undefined)fail("Tag(): 'parameters' is required");
            const types=sequence(given,"Tag(): 'parameters'");
            for(let i=0;i<types.length;i++){
                const type=types[i]=str(types[i]);
                if(!isType(type))fail("Tag(): '"+type+"' is not a WebAssembly type");
            }
            register("tag",newTag(types,types.length),this);
        }
    }
    const isType=type=>type==="i32"||type==="i64"||type==="f32"||type==="f64"||type==="v128"||type==="externref"||type==="anyfunc"||type==="funcref";
    class Exception{
        constructor(tag,payload){
            const t=get(tag,"Tag").value;
            if(t===newTag())fail("Exception(): the tag must not be WebAssembly.JSTag");
            const list=sequence(payload,"Exception(): Argument 1"),made=newException(t,list,list.length);
            if(made===undefined)fail("Exception(): the number of values is not that of the tag");
            put(this,"Exception",made[1]);
            P.mapSet(objects,made[0],new P.WeakRef(this));
        }
        is(tag){
            const s=get(this,"Exception");
            return exceptionValues(s.value,get(tag,"Tag").value)!==undefined;
        }
        getArg(tag,index){
            const s=get(this,"Exception"),t=get(tag,"Tag");
            if(arguments.length<2)fail("Exception.getArg(): Argument 1 is required");
            const n=floor(+index);
            const values=exceptionValues(s.value,t.value);
            if(values===undefined)fail("Exception.getArg(): the exception is of another tag");
            if(!(n>=0&&n<values.length))throw new Range("WebAssembly.Exception.getArg(): there is no such value");
            return values[n];
        }
    }
    classes.memory=Memory;classes.table=Table;classes.global=Global;classes.tag=Tag;

    // Promises, with the methods as they were before the page ran.
    const later=run=>P.promiseThen(new P.Promise(resolve=>resolve()),run);
    const started=run=>{try{return run()}catch(e){return new P.Promise((_,reject)=>reject(e))}};
    const moduleOf=handle=>put(P.create(Module.prototype),"Module",handle);
    const instanceOf=(handle,given)=>put(P.create(Instance.prototype),"Instance",link(handle,given));
    // The bytes are copied before the call returns; the page may write over them.
    const copied=(value,what)=>bytesOf(source(value,what),true);
    function both(handle,object){
        const module=moduleOf(handle);
        return {module,instance:instanceOf(handle,read(handle,object))};
    }
    function response(value,what,options,then){
        return P.promiseThen(new P.Promise(resolve=>resolve(value)),r=>{
            const R=G.Response;
            if(typeof R!=="function"||!(r instanceof R))fail(what+"(): Argument 0 must be a Response");
            if(!r.ok)fail(what+"(): HTTP status code is not ok");
            const type=r.headers.get("content-type");
            const at=type===null?"":P.toLower(P.trim(type));
            if(at!=="application/wasm")fail(what+"(): Incorrect response MIME type. Expected 'application/wasm'.");
            return P.promiseThen(r.arrayBuffer(),bytes=>then(build(bytes,what,options)));
        });
    }
    const api={
        validate(bytes){
            source(bytes,"validate");
            const o=optionsOf(arguments[1],"validate");
            return typeof compile(bytes,o.strings,o.constants)!=="string";
        },
        compile(bytes){const options=arguments[1];return started(()=>{
            source(bytes,"compile");
            const o=optionsOf(options,"compile"),b=copied(bytes,"compile");
            return later(()=>moduleOf(build(b,"compile",o)));
        })},
        instantiate(value,object){const options=arguments[2];return started(()=>{
            const s=typeof value==="object"&&value!==null?has(slot,value):undefined;
            if(object!==undefined&&(object===null||typeof object!=="object"&&typeof object!=="function"))fail("instantiate(): Argument 1 must be an object");
            if(s&&s.kind==="Module"){
                const given=read(s.value,object);
                return later(()=>instanceOf(s.value,given));
            }
            source(value,"instantiate");
            const o=optionsOf(options,"instantiate"),b=copied(value,"instantiate");
            return P.promiseThen(later(()=>build(b,"instantiate",o)),handle=>both(handle,object));
        })},
        compileStreaming(value){const options=arguments[1];return started(()=>response(value,"compileStreaming",optionsOf(options,"compileStreaming"),moduleOf))},
        instantiateStreaming(value,object){const options=arguments[2];return started(()=>response(value,"instantiateStreaming",optionsOf(options,"instantiateStreaming"),handle=>both(handle,object)))},
    };
    for(const [name,length] of [["instantiate",1],["instantiateStreaming",1]])
        def(api[name],"length",{__proto__:null,value:length,configurable:true});
    const WebAssembly=P.create(P.ObjectPrototype);
    def(WebAssembly,tag,{__proto__:null,value:"WebAssembly",configurable:true});
    const names=P.reflectOwnKeys(api);
    for(let i=0;i<names.length;i++)def(WebAssembly,names[i],{__proto__:null,value:api[names[i]],writable:true,enumerable:true,configurable:true});
    def(WebAssembly,"JSTag",{__proto__:null,get:P.getOwnPropertyDescriptor({get JSTag(){return wrap("tag",newTag())}},"JSTag").get,enumerable:true,configurable:true});
    const all={__proto__:null,Module,Instance,Memory,Table,Global,Tag,Exception,CompileError:errors.CompileError,LinkError:errors.LinkError,RuntimeError:errors.RuntimeError};
    const keys=P.reflectOwnKeys(all);
    for(let i=0;i<keys.length;i++){
        const C=all[keys[i]];
        def(WebAssembly,keys[i],{__proto__:null,value:C,writable:true,configurable:true});
        if(i>6)continue;
        // The members of an interface are enumerable, a class makes them not.
        for(const o of [C,C.prototype]){
            const own=P.reflectOwnKeys(o);
            for(let j=0;j<own.length;j++){
                const k=own[j];
                if(k==="constructor"||k==="prototype"||(k==="length"||k==="name")&&o===C)continue;
                def(o,k,{__proto__:null,enumerable:true});
            }
        }
        def(C.prototype,tag,{__proto__:null,value:"WebAssembly."+keys[i],configurable:true});
    }
    // For structured clones (navigation/clone.js), which copy the handle; null for what has none.
    P.clones.handleOf=o=>{const s=has(slot,o);return s&&(s.kind==="Module"?s.value:null)};
    P.clones.moduleOf=moduleOf;
    share(G,"WebAssembly",{__proto__:null,value:WebAssembly,writable:true,configurable:true});
})
