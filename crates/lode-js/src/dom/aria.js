// Reflections on internals are defaults. They never write the author's attributes.
(function(internalsHost){
    "use strict";
    const bind=f=>Function.call.bind(f), str=String, freeze=Object.freeze, ElementCtor=Element;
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
        const scope=root(el);
        if(scope.nodeType===1&&attr(scope,"id")===id)return scope;
        if(scope.getElementById)return scope.getElementById(id);
        const walker=el.ownerDocument.createTreeWalker(scope,1);
        for(let i=0;i<8192;i++){
            const item=walker.nextNode();if(!item)break;
            if(attr(item,"id")===id)return item;
        }
        return null;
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
                if(value!==null&&value.length>4096)throw new DOMException("ARIA limit","QuotaExceededError");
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
                        items=[];
                        for(const id of value.trim().split(/[ \n\t\r\f]+/,256)){
                            const ref=resolve(el,id);if(ref)append(items,ref);
                        }
                    }
                    return one?items[0]??null:freeze(items);
                },
                set(v){
                    if(v==null){write(this,key,null);return}
                    const items=bare([],null);
                    for(const ref of one?[v]:v){
                        if(!(ref instanceof ElementCtor))throw new TypeError("Expected Element");
                        if(items.length>=256)throw new DOMException("ARIA references","QuotaExceededError");
                        items[items.length]=ref;
                    }
                    write(this,key,"");state(this)["@"+key]=items;
                }
            });
        }
    }
    install(Element.prototype,false);
    install(ElementInternals.prototype,true);
})
