// The page constructor accepts iterables. The trusted path never passes
// native point records or temporary touch arrays to an iterator.
(function(P,expose,UI){
    "use strict";
    const define=P.defineProperty, freeze=P.freeze, setProto=P.setPrototypeOf;
    const points=new P.WeakMap(),lists=new P.WeakMap();
    const get=P.weakMapGet, set=P.weakMapSet, Type=P.TypeError;
    const put=(o,k,v)=>define(o,k,{__proto__:null,value:v,enumerable:true});
    const fields=["clientX","clientY","force","identifier","pageX","pageY","radiusX","radiusY","rotationAngle","screenX","screenY"];
    const flags=["altKey","ctrlKey","metaKey","shiftKey"];
    class Touch {
        constructor(o){
            for(let i=0;i<fields.length;i++){
                const k=fields[i],raw=o?.[k];
                if(k==="identifier"){
                    if(raw===undefined)throw new Type("Missing touch identifier");
                    put(this,k,raw|0);
                }else{
                    const n=raw===undefined?0:+raw;
                    if(!P.isFinite(n))throw new Type("Non-finite touch field");
                    put(this,k,n);
                }
            }
            const target=o.target;
            if(target==null)throw new Type("Missing touch target");
            // A null listener checks the native EventTarget brand without
            // reading or modifying any listener list.
            P.removeEventListener(target,"",null);
            put(this,"target",target);
            set(points,this,true);
            freeze(this);
        }
    }
    function finish(list,n){
        set(lists,list,n);
        put(list,"length",n);
        return freeze(list);
    }
    function size(list){
        const n=get(lists,list);
        if(n===undefined)throw new Type("Illegal invocation");
        return n;
    }
    class TouchList {
        constructor(items){
            let i=0;
            if(items!==undefined)for(const p of items){
                if(i===16)throw new P.DOMException("Touch limit","QuotaExceededError");
                if(!get(points,p))throw new Type("Touch expected");
                put(this,i++,p);
            }
            finish(this,i);
        }
        item(n){
            const len=size(this);
            if(!arguments.length)throw new Type("Missing touch index");
            n=n>>>0;
            return n<len?this[n]:null;
        }
        [P.iterator](){size(this);return P.arrayValues(this)}
    }
    function modifiers(e,o){
        for(let i=0;i<flags.length;i++)put(e,flags[i],!!o[flags[i]]);
    }
    class TouchEvent extends UI{
        constructor(t,o={}){
            if(o==null)o={__proto__:null};
            if(typeof o!=="object"&&typeof o!=="function")throw new Type("Invalid touch options");
            super(t,o);
            setProto(this,new.target.prototype);
            modifiers(this,o);
            put(this,"changedTouches",new TouchList(o.changedTouches));
            put(this,"targetTouches",new TouchList(o.targetTouches));
            put(this,"touches",new TouchList(o.touches));
        }
    }
    const classes=[Touch,TouchList,TouchEvent];
    for(let i=0;i<classes.length;i++){
        const c=classes[i];
        expose(P.global,c.name,{__proto__:null,value:c,writable:true,configurable:true});
    }
    function point(row){
        return new Touch({__proto__:null,identifier:row[0],target:row[1],clientX:row[2],clientY:row[3],
            screenX:row[2],screenY:row[3],pageX:row[2],pageY:row[3]+row[4],radiusX:1,radiusY:1,force:row[5]});
    }
    const empty=()=>P.create(TouchList.prototype);
    return function(e,rows,delta){
        const change=point(delta),all=empty(),target=empty(),changed=empty();
        put(changed,0,change);
        let matches=0;
        for(let i=0;i<rows.length;i++){
            const row=rows[i],t=row[0]===change.identifier?change:point(row);
            put(all,i,t);
            if(t.target===change.target)put(target,matches++,t);
        }
        setProto(e,TouchEvent.prototype);
        put(e,"touches",finish(all,rows.length));
        put(e,"changedTouches",finish(changed,1));
        put(e,"targetTouches",finish(target,matches));
        modifiers(e,{__proto__:null});
    };
})
