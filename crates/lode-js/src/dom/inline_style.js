// A retained style declaration stays live across direct attribute writes.
(function (operation) {
    "use strict";
    const bind = fn => Function.call.bind(fn);
    const get=bind(WeakMap.prototype.get), set=bind(WeakMap.prototype.set);
    const lower=bind(String.prototype.toLowerCase), iter=bind(Array.prototype.values);
    const apply=Reflect.apply, fallback=Reflect.get, has=Reflect.has;
    const create=Object.create, define=Object.defineProperty, ProxyCtor=Proxy;
    const stringify=String, iterator=Symbol.iterator, ErrorCtor=TypeError;
    const rules=new WeakMap();
    const owners=new WeakMap(), styles=new WeakMap(), proto=CSSStyleDeclaration.prototype;
    const index=k=>typeof k==="string" && k!=="4294967295" && stringify(k>>>0)===k;
    function run(style,op,name="",value="",priority="") {
        const node=get(owners,style);
        if (!node) {
            const rule=get(rules,style);
            if(!rule)throw new ErrorCtor("Illegal invocation");
            return rule.operation(op,name,value,priority);
        }
        return apply(operation,node,[op,name,value,priority]);
    }
    function cssName(k) {
        if (k==="cssFloat") return "float";
        if (k.length>1024 || k[0]==="-" && k[1]==="-") return k;
        let s=k[0]==="w"&&k[1]==="e"&&k[2]==="b"&&k[3]==="k"&&k[4]==="i"&&k[5]==="t"&&k[6]>="A"&&k[6]<="Z"?"-":"";
        for(let i=0;i<k.length;++i){
            const ch=k[i];
            s += ch>="A" && ch<="Z" ? "-"+lower(ch) : ch;
        }
        return s;
    }
    const api={
        get length(){return run(this,"length");},
        get cssText(){return run(this,"text");},
        get parentRule(){return get(rules,this)?.parent??null;},
        getPropertyValue(name){if(!arguments.length)throw new ErrorCtor("Expected a property");return run(this,"get",name);},
        getPropertyPriority(name){if(!arguments.length)throw new ErrorCtor("Expected a property");return run(this,"priority",name);},
        setProperty(name,value,priority=""){
            if(arguments.length<2)throw new ErrorCtor("Expected a property and a value");
            return run(this,"set",name,value===null?"":value,priority??"");
        },
        removeProperty(name){if(!arguments.length)throw new ErrorCtor("Expected a property");return run(this,"remove",name);},
        item(i){if(!arguments.length)throw new ErrorCtor("Expected an index");return run(this,"item",i>>>0);},
        [iterator](){return iter(run(this,"keys"));},
    };
    const ownKeys=Reflect.ownKeys,descriptor=Reflect.getOwnPropertyDescriptor;
    const setProto=Object.setPrototypeOf,defineKey=Reflect.defineProperty,removeKey=Reflect.deleteProperty;
    const handler={__proto__:null,
        has(t,k){return index(k)?+k<run(t,"length"):has(t,k)},
        ownKeys(t){
            const keys=setProto([],null),other=ownKeys(t),n=run(t,"length");
            for(let i=0;i<n;i++)keys[i]=stringify(i);
            for(let i=0;i<other.length;i++)keys[keys.length]=other[i];
            return keys;
        },
        getOwnPropertyDescriptor(t,k){
            if(index(k)){
                const value=run(t,"item",k);
                if(value)return {__proto__:null,value,enumerable:true,writable:false,configurable:true};
                return;
            }
            const d=descriptor(t,k);
            if(d)return setProto(d,null);
        },
        defineProperty(t,k,d){return !index(k)&&defineKey(t,k,d)},
        deleteProperty(t,k){return index(k)?+k>=run(t,"length"):removeKey(t,k)},
        preventExtensions(){return false},
        get(t,k,r){
            // Not `has(api,k)`: a symbol a page put on Object.prototype comes after the
            // prototype's own (`Symbol.toStringTag`).
            if (typeof k!=="string")return fallback(k===iterator?api:t,k,r);
            if (k==="constructor")return fallback(t,k,r);
            if (has(api,k)) return fallback(api,k,r);
            if (index(k))return run(r,"item",k)||undefined;
            return run(r,"get",cssName(k));
        },
        set(t,k,v,r){
            if(k==="cssText"){run(r,"replace","",v);return true;}
            if(typeof k!=="string"||index(k)||has(api,k))return false;
            run(r,"set",cssName(k),v===null?"":v);
            return true;
        }
    };
    define(Element.prototype,"style",{__proto__:null,enumerable:true,configurable:true,
        get(){
            let style=get(styles,this);
            if(!style){
                apply(operation,this,["length",""]);
                const target=create(proto);
                set(owners,target,this);
                style=new ProxyCtor(target,handler);
                set(owners,style,this);set(styles,this,style);
            }
            return style;
        },
        set(v){apply(operation,this,["replace","",v]);}
    });
    // Captured privately by the DOM primordials. Rule declarations
    // share the reflection and indexing of element.style but have no node.
    return function(parent,operation){
        const target=create(proto),style=new ProxyCtor(target,handler);
        const binding={__proto__:null,parent,operation};
        set(rules,target,binding);
        set(rules,style,binding);
        return style;
    };
})
