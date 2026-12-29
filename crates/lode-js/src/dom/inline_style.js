// The members and the rare traps of `element.style`; `inline_style.rs` answers the reads and
// writes on a style object itself. Returns the members, over what any object has, and what makes
// the declarations of a CSS rule: these have no element, and `operation(op, name, value, priority)`
// reads and writes them.
(function (hosted, methods, operation, getStyle, setStyle) {
    "use strict";
    const bind = fn => Function.call.bind(fn);
    const lower=bind(String.prototype.toLowerCase), iter=bind(Array.prototype.values);
    const apply=Reflect.apply, fallback=Reflect.get, has=Reflect.has;
    const define=Object.defineProperty;
    const stringify=String, iterator=Symbol.iterator;
    const index=k=>typeof k==="string" && k!=="4294967295" && stringify(k>>>0)===k;
    const get=bind(WeakMap.prototype.get), put=bind(WeakMap.prototype.set);
    const create=Object.create, ProxyCtor=Proxy, ErrorCtor=TypeError;
    const rules=new WeakMap(), proto=CSSStyleDeclaration.prototype;
    // `undefined` is a text like any other, and seldom a value: it changes nothing.
    const written=v=>v===null?"":v===undefined?"undefined":v;
    function run(style,op,name="",value="",priority="") {
        const rule=get(rules,style);
        if(!rule)return apply(operation,style,[op,name,value]);
        return op==="replace"?rule.operation(op,"",name,""):rule.operation(op,name,value,priority);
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
        ...methods,
        get length(){return run(this,"length");},
        get cssText(){return run(this,"text");},
        get parentRule(){return get(rules,this)?.parent??null;},
        item(i){if(!arguments.length)throw new TypeError("Expected an index");return run(this,"item",i>>>0);},
        [iterator](){return iter(run(this,"keys"));},
    };
    const property=n=>{if(!n)throw new ErrorCtor("Expected a property");};
    const ruleApi={__proto__:api,
        getPropertyValue(name){property(arguments.length);return run(this,"get",name);},
        getPropertyPriority(name){property(arguments.length);return run(this,"priority",name);},
        setProperty(name,value,priority=""){
            if(arguments.length<2)throw new ErrorCtor("Expected a property and a value");
            return run(this,"set",name,written(value),priority??"");
        },
        removeProperty(name){property(arguments.length);return run(this,"remove",name);},
    };
    const ownKeys=Reflect.ownKeys,descriptor=Reflect.getOwnPropertyDescriptor;
    const setProto=Object.setPrototypeOf,defineKey=Reflect.defineProperty,removeKey=Reflect.deleteProperty;
    const traps=api=>({__proto__:null,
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
            if(k==="cssText"){run(r,"replace",v);return true;}
            if(typeof k!=="string"||index(k)||has(api,k))return false;
            run(r,"set",cssName(k),written(v));
            return true;
        }
    });
    const handler=traps(api), ruleHandler=traps(ruleApi);
    for(const trap of ownKeys(handler))hosted[trap]=handler[trap];
    for(const of of [HTMLElement,SVGElement,MathMLElement])
        define(of.prototype,"style",{__proto__:null,enumerable:true,configurable:true,get:getStyle,set:setStyle});
    return {__proto__:null,members:api,rule(parent,operation){
        const target=create(proto),style=new ProxyCtor(target,ruleHandler);
        const binding={__proto__:null,parent,operation};
        put(rules,target,binding);
        put(rules,style,binding);
        return style;
    }};
})
