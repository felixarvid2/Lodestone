// The page constructor accepts iterables. The trusted path never passes
// native point records or temporary touch arrays to an iterator.
(function(P,expose,UI){
    "use strict";
    const define=P.defineProperty, freeze=P.freeze, setProto=P.setPrototypeOf;
    const lists=new P.WeakMap();
    const get=P.weakMapGet, set=P.weakMapSet, Type=P.TypeError;
    const put=(o,k,v)=>define(o,k,{__proto__:null,value:v,enumerable:true});
    const fields=["clientX","clientY","force","identifier","pageX","pageY","radiusX","radiusY","rotationAngle","screenX","screenY"];
    const flags=["altKey","ctrlKey","metaKey","shiftKey"];
    class Touch {
        constructor(o){
            const row={__proto__:null};
            for(let i=0;i<fields.length;i++){
                const k=fields[i],raw=o?.[k];
                if(k==="identifier"){
                    if(raw===undefined)throw new Type("Missing touch identifier");
                    row[k]=raw|0;
                }else{
                    const n=raw===undefined?0:+raw;
                    if(!P.isFinite(n))throw new Type("Non-finite touch field");
                    row[k]=n;
                }
            }
            const target=o.target;
            if(target==null)throw new Type("Missing touch target");
            // A null listener checks the native EventTarget brand without
            // reading or modifying any listener list.
            P.removeEventListener(target,"",null);
            row.target=target;
            points(this,row);
        }
    }
    const points=P.fields(Touch.prototype,["clientX","clientY","force","identifier","pageX","pageY","radiusX","radiusY",
        "rotationAngle","screenX","screenY","target"]);
    function finish(list,n){
        set(lists,list,n);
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
                if(!points(p))throw new Type("Touch expected");
                put(this,i++,p);
            }
            finish(this,i);
        }
        get length(){return size(this)}
        item(n){
            const len=size(this);
            if(!arguments.length)throw new Type("Missing touch index");
            n=n>>>0;
            return n<len?this[n]:null;
        }
        [P.iterator](){size(this);return P.arrayValues(this)}
    }
    function modifiers(o){
        const row={__proto__:null};
        for(let i=0;i<flags.length;i++)row[flags[i]]=!!o[flags[i]];
        return row;
    }
    class TouchEvent extends UI{
        constructor(t,o={}){
            if(o==null)o={__proto__:null};
            if(typeof o!=="object"&&typeof o!=="function")throw new Type("Invalid touch options");
            super(t,o);
            setProto(this,new.target.prototype);
            const row=modifiers(o);
            row.changedTouches=new TouchList(o.changedTouches);
            row.targetTouches=new TouchList(o.targetTouches);
            row.touches=new TouchList(o.touches);
            touched(this,row);
        }
    }
    const touched=P.fields(TouchEvent.prototype,["altKey","ctrlKey","metaKey","shiftKey","changedTouches","targetTouches",
        "touches"]);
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
            const row=rows[i],t=row[0]===delta[0]?change:point(row);
            put(all,i,t);
            if(row[1]===delta[1])put(target,matches++,t);
        }
        setProto(e,TouchEvent.prototype);
        const values=modifiers({__proto__:null});
        values.touches=finish(all,rows.length);
        values.changedTouches=finish(changed,1);
        values.targetTouches=finish(target,matches);
        touched(e,values);
    };
})
