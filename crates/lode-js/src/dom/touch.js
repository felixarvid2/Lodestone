// The page constructor accepts iterables. The trusted path never passes
// native point records or temporary touch arrays to an iterator.
(function(P,expose,UI){
    "use strict";
    const define=P.defineProperty, freeze=P.freeze, setProto=P.setPrototypeOf;
    const points=new P.WeakMap(),lists=new P.WeakMap();
    const get=P.weakMapGet, set=P.weakMapSet, Type=P.TypeError;
    const put=(o,k,v)=>define(o,k,{__proto__:null,value:v,enumerable:true});
    const fields=["clientX","clientY","screenX","screenY","pageX","pageY","radiusX","radiusY","rotationAngle","force"];
    const flags=["ctrlKey","shiftKey","altKey","metaKey"];
    class Touch {
        constructor(o){
            const target=o?.target, identifier=o?.identifier;
            if(!target||identifier==null)throw new Type("Touch needs a target and identifier");
            put(this,"target",target);
            put(this,"identifier",identifier|0);
            for(let i=0;i<fields.length;i++){
                const k=fields[i];
                put(this,k,+(o[k]??0));
            }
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
        item(n){const len=size(this);n=n>>>0;return n<len?this[n]:null}
        [P.iterator](){size(this);return P.arrayValues(this)}
    }
    function modifiers(e,o){
        for(let i=0;i<flags.length;i++)put(e,flags[i],!!o[flags[i]]);
    }
    class TouchEvent extends UI{
        constructor(t,o={}){
            super(t,o);
            setProto(this,new.target.prototype);
            put(this,"touches",new TouchList(o.touches));
            put(this,"changedTouches",new TouchList(o.changedTouches));
            put(this,"targetTouches",new TouchList(o.targetTouches));
            modifiers(this,o);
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
