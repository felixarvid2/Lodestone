// Reflections on internals are defaults. They never write the author's attributes.
(function(internalsHost){
    "use strict";
    const bind=f=>Function.call.bind(f), str=String, freeze=Object.freeze, Exception=DOMException, Invalid=TypeError;
    const getter=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
    const type=getter(Node.prototype,"nodeType"),first=getter(Node.prototype,"firstChild"),
        parent=getter(Node.prototype,"parentNode"),next=getter(Node.prototype,"nextSibling");
    const docId=bind(Document.prototype.getElementById),fragmentId=bind(DocumentFragment.prototype.getElementById);
    const slice=bind(String.prototype.slice);
    const attr=bind(Element.prototype.getAttribute), put=bind(Element.prototype.setAttribute),
        remove=bind(Element.prototype.removeAttribute),root=bind(Node.prototype.getRootNode);
    const define=Object.defineProperty,bare=Object.setPrototypeOf,make=Object.create;
    function append(a,v){define(a,a.length,{__proto__:null,value:v,enumerable:true,writable:true,configurable:true})}
    const slots=new WeakMap(),get=bind(WeakMap.prototype.get),set=bind(WeakMap.prototype.set);
    function state(target){
        let s=get(slots,target);
        if(!s){s=make(null);set(slots,target,s)}
        return s;
    }
    const names=("Atomic AutoComplete BrailleLabel BrailleRoleDescription Busy Checked ColCount ColIndex "+
        "ColIndexText ColSpan Current Description Disabled DropEffect Expanded Grabbed HasPopup Hidden Invalid "+
        "KeyShortcuts Label Level Live Modal MultiLine MultiSelectable Orientation Placeholder PosInSet "+
        "Pressed ReadOnly Relevant Required RoleDescription RowCount RowIndex RowIndexText RowSpan "+
        "Selected SetSize Sort ValueMax ValueMin ValueNow ValueText ActiveDescendant Controls DescribedBy "+
        "Details ErrorMessage FlowTo LabelledBy Owns").split(" ");
    const refs=["ActiveDescendant","Controls","DescribedBy","Details","ErrorMessage","FlowTo","LabelledBy","Owns"];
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
        const owner=target=>internal?internalsHost(target):target;
        function read(target,key){
            if(internal){owner(target);return state(target)[key]??null}
            return attr(target,key);
        }
        function write(target,key,value){
            if(internal){
                owner(target);
                if(value!==null&&value.length>4096)throw new Exception("ARIA limit","QuotaExceededError");
                state(target)[key]=value;
            }else if(value===null)remove(target,key);
            else put(target,key,value);
            delete state(target)["@"+key];
        }
        for(const suffix of ["",...names]){
            const key=suffix?"aria-"+suffix.toLowerCase():"role",prop=suffix?"aria"+suffix:"role";
            Object.defineProperty(proto,prop,{__proto__:null,configurable:true,enumerable:true,
                get(){return read(this,key)},
                set(v){write(this,key,v==null?null:str(v))}
            });
            if(!refs.includes(suffix))continue;
            const one=suffix==="ActiveDescendant";
            Object.defineProperty(proto,prop+(one?"Element":"Elements"),{__proto__:null,configurable:true,enumerable:true,
                get(){
                    const el=owner(this),value=read(this,key),s=state(this);
                    if(value===null){delete s["@"+key];return null}
                    let items=s["@"+key];
                    if(items&&value===""){
                        const scope=root(el);
                        const result=[];
                        for(let i=0;i<items.length;i++)if(root(items[i])===scope)append(result,items[i]);
                        items=result;
                    }else{
                        delete s["@"+key];
                        if(one)return resolve(el,value);
                        items=resolveList(el,value);
                    }
                    return one?(items.length?items[0]:null):freeze(items);
                },
                set(v){
                    if(v==null){write(this,key,null);return}
                    const items=bare([],null);
                    function add(ref){
                        if(type(ref)!==1)throw new Invalid("Expected Element");
                        if(items.length>=256)throw new Exception("ARIA references","QuotaExceededError");
                        items[items.length]=ref;
                    }
                    if(one)add(v);
                    else for(const ref of v)add(ref);
                    write(this,key,"");state(this)["@"+key]=items;
                }
            });
        }
    }
    install(Element.prototype,false);
    install(ElementInternals.prototype,true);
})
