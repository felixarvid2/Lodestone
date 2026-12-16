// File selection always goes through the native picker and its activation
// check. Raw picker bytes never pass through a public iterator or constructor.
(function(P,expose,C,ask,blob){
    "use strict";
    const def=P.defineProperty, get=P.weakMapGet, set=P.weakMapSet;
    const attr=P.attr, toggle=C.toggle, put=P.attribute, str=P.String, lower=P.lower;
    const ip=C.input, Type=P.TypeError, token={__proto__:null};
    const prop=(o,k,get,set)=>expose(o,k,{__proto__:null,configurable:true,enumerable:true,get,set});
    const fire=(o,type,bubbles)=>P.dispatchEvent(o,new P.Event(type,{__proto__:null,bubbles}));
    const empty=new P.WeakMap(),lists=new P.WeakMap(), readValue=C.read, writeValue=C.write;
    const check=o=>{if(!get(lists,o))throw new Type("Illegal invocation")};
    const isFile=el=>lower(attr(el,"type")??"")==="file";
    class FileList{
        constructor(t,list){
            if(t!==token)throw new Type("Illegal constructor");
            let length=0;
            if(list)for(let i=0;i<list.length;i+=4){
                const file=blob(list[i+3],"fromBytes",list[i+1],list[i],list[i+2]);
                def(this,length++,{__proto__:null,value:file,enumerable:true});
            }
            set(lists,this,true);
            def(this,"length",{__proto__:null,value:length});
        }
        item(i){check(this);i>>>=0;return i<this.length?this[i]:null}
        *[P.iterator](){check(this);for(let i=0;i<this.length;i++)yield this[i]}
    }
    expose(P.global,"FileList",{__proto__:null,value:FileList,configurable:true,writable:true});
    const list=el=>{
        if(!isFile(el)){set(empty,el,null);return null}
        const selected=ask("selected",el);
        if(selected)return selected;
        let current=get(empty,el);
        if(!current){current=new FileList(token);set(empty,el,current)}
        return current;
    };
    prop(ip,"files",function(){return list(this)},function(v){
        if(!isFile(this)||v===null)return;
        if(!get(lists,v))throw new Type("Expected FileList");
        ask("selected",this,v.length?v:null);set(empty,this,v.length?null:v);
    });
    prop(ip,"value",function(){
        const l=list(this);return l?l.length?"C:\\fakepath\\"+C.name(l[0]):"":readValue(this);
    },function(v){writeValue(this,v);if(isFile(this)){ask("selected",this,null);set(empty,this,null)}});
    prop(ip,"accept",function(){return attr(this,"accept")??""},function(v){put(this,"accept",str(v))});
    const names=["multiple","webkitdirectory"];
    for(let i=0;i<names.length;i++){
        const k=names[i];
        prop(ip,k,function(){return attr(this,k)!==null},function(v){toggle(this,k,!!v)});
    }
    function pick(el){
        const result=ask("picker",el);
        if(result===null){fire(el,"cancel",true);return}
        if(isFile(el)){ask("selected",el,new FileList(token,result),true);set(empty,el,null)}
        else writeValue(el,result);
        fire(el,"input",true);fire(el,"change",true);
    }
    expose(ip,"showPicker",{__proto__:null,configurable:true,writable:true,value:function(){pick(this)}});
    return function defaultPick(el){try{pick(el)}catch{}};
})
