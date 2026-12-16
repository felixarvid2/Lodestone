// Reflections on internals are defaults. They never write the author's attributes.
(function(P,share,K,references){
    "use strict";
    const str=P.String,freeze=P.freeze,Exception=P.DOMException,Invalid=P.TypeError;
    const type=K.type,first=K.first,parent=K.parent,next=K.next,root=K.root;
    const docId=K.docId,fragmentId=K.fragmentId,slice=P.stringSlice;
    const attr=P.attr,put=P.attribute,remove=K.remove;
    const define=P.defineProperty,bare=P.setPrototypeOf,make=P.create;
    function append(a,v){define(a,a.length,{__proto__:null,value:v,enumerable:true,writable:true,configurable:true})}
    const slots=new P.WeakMap(),get=P.weakMapGet,set=P.weakMapSet;
    function state(target){
        let s=get(slots,target);
        if(!s){s=make(null);set(slots,target,s)}
        return s;
    }
    function resolve(el,id){
        if(!id)return null;
        const scope=root(el),kind=type(scope);
        if(kind===9)return docId(scope,id);
        if(kind===11)return fragmentId(scope,id);
        if(kind!==1)return null;
        if(attr(scope,"id")===id)return scope;
        // Detached subtrees have no document ID index. Keep the existing
        // walk limit and use the original links, even before the page has
        // touched TreeWalker or after it has replaced the factory.
        let n=first(scope),remaining=8192;
        while(n&&remaining){
            if(type(n)===1){
                remaining--;
                if(attr(n,"id")===id)return n;
            }
            const child=first(n);
            if(child){n=child;continue}
            while(n!==scope&&!next(n))n=parent(n);
            if(n===scope)break;
            n=next(n);
        }
        return null;
    }
    const space=c=>c===" "||c==="\t"||c==="\n"||c==="\f"||c==="\r";
    function resolveList(el,value){
        const result=[];
        for(let i=0,count=0;i<value.length&&count<256;){
            if(space(value[i])){i++;continue}
            const start=i++;
            while(i<value.length&&!space(value[i]))i++;
            const ref=resolve(el,slice(value,start,i));
            if(ref)append(result,ref);
            count++;
        }
        return result;
    }
    function install(proto,internal){
        const owner=target=>internal?K.host(target):target;
        function read(target,key){
            if(internal){owner(target);return state(target)[key]??null}
            return attr(target,key);
        }
        function write(target,key,value){
            if(internal){
                const el=owner(target);
                if(value!==null&&value.length>4096)throw new Exception("ARIA limit","QuotaExceededError");
                state(target)[key]=value;
                references(el,key,true,null);
            }else if(value===null)remove(target,key);
            else put(target,key,value);
        }
        for(let i=0;i<K.names.length;i++){
            const prop=K.names[i],one=K.ends(prop,"Element"),many=K.ends(prop,"Elements");
            const base=one?slice(prop,0,-7):many?slice(prop,0,-8):prop;
            const key=prop==="role"?prop:"aria-"+P.lower(slice(base,4));
            if(!one&&!many){
                share(proto,prop,{__proto__:null,configurable:true,enumerable:true,
                    get(){return read(this,key)},
                    set(v){write(this,key,v==null?null:str(v))}
                });
                continue;
            }
            share(proto,prop,{__proto__:null,configurable:true,enumerable:true,
                get(){
                    const el=owner(this),value=read(this,key);
                    if(value===null)return null;
                    if(value===""){
                        const refs=references(el,key,internal);
                        return one?(refs.length?refs[0]:null):freeze(refs);
                    }
                    return one?resolve(el,value):freeze(resolveList(el,value));
                },
                set(v){
                    const el=owner(this);
                    if(v==null){write(this,key,null);return}
                    const items=bare([],null);
                    function add(ref){
                        if(type(ref)!==1)throw new Invalid("Expected Element");
                        if(items.length>=256)throw new Exception("ARIA references","QuotaExceededError");
                        items[items.length]=ref;
                    }
                    if(one)add(v);
                    else for(const ref of v)add(ref);
                    write(this,key,"");
                    references(el,key,internal,items);
                }
            });
        }
    }
    install(P.ElementPrototype,false);
    install(K.internals,true);
})
