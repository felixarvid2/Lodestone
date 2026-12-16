// File selection always goes through the native picker and its activation
// check. Raw picker bytes never pass through a public iterator or constructor.
(function(P,expose,C,ask,blob){
    "use strict";
    const def=P.defineProperty, get=P.weakMapGet, set=P.weakMapSet;
    const attr=P.attr, toggle=C.toggle, put=P.attribute, str=P.String;
    const ip=C.input, Type=P.TypeError, token={__proto__:null};
    const prop=(o,k,get,set)=>expose(o,k,{__proto__:null,configurable:true,enumerable:true,get,set});
    const fire=(o,type,bubbles)=>P.dispatchEvent(o,new P.Event(type,{__proto__:null,bubbles}));
    const empty=new P.WeakMap(),lists=new P.WeakMap(), readValue=C.read, writeValue=C.write;
    const filesOf=view=>{
        const files=get(lists,view);
        if(!files)throw new Type("Illegal invocation");
        return files;
    };
    const isFile=el=>ask("input",el);
    class FileList{
        constructor(t,files=P.setPrototypeOf([],null)){
            if(t!==token)throw new Type("Illegal constructor");
            for(let i=0;i<files.length;i++)
                def(this,i,{__proto__:null,value:files[i],enumerable:true});
            set(lists,this,files);
        }
        item(i){
            const files=filesOf(this);
            if(!arguments.length)throw new Type("Expected index");
            i>>>=0;
            return i<files.length?files[i]:null;
        }
        [P.iterator](){return P.arrayValues(filesOf(this))}
    }
    def(FileList.prototype,"length",{__proto__:null,configurable:true,enumerable:true,
        get(){return filesOf(this).length}});
    def(FileList.prototype,P.toStringTag,{__proto__:null,value:"FileList",configurable:true});
    expose(P.global,"FileList",{__proto__:null,value:FileList,configurable:true,writable:true});
    const list=el=>{
        if(!isFile(el)){set(empty,el,null);return null}
        const selected=ask("selected",el);
        if(selected)return selected.view;
        let current=get(empty,el);
        if(!current){current=new FileList(token);set(empty,el,current)}
        return current;
    };
    // Keep the public view and the private entries together. Neither a
    // shadowed length nor a replaced iterator can change a later submission.
    function assign(el,view,files,picked){
        const record=files.length?{__proto__:null,view,files}:null;
        ask("selected",el,record,picked);
        set(empty,el,record?null:view);
    }
    prop(ip,"files",function(){return list(this)},function(v){
        const file=isFile(this);
        if(v==null)return;
        const files=filesOf(v);
        if(file)assign(this,v,files,false);
    });
    prop(ip,"value",function(){
        const view=list(this);
        if(!view)return readValue(this);
        const files=filesOf(view);
        return files.length?"C:\\fakepath\\"+C.name(files[0]):"";
    },function(v){writeValue(this,v);if(isFile(this)){ask("selected",this,null);set(empty,this,null)}});
    prop(ip,"accept",function(){isFile(this);return attr(this,"accept")??""},function(v){
        isFile(this);
        if(typeof v==="symbol")throw new Type("Expected a string");
        put(this,"accept",str(v));
    });
    const names=["multiple","webkitdirectory"];
    for(let i=0;i<names.length;i++){
        const k=names[i];
        prop(ip,k,function(){isFile(this);return attr(this,k)!==null},function(v){isFile(this);toggle(this,k,!!v)});
    }
    function pick(el){
        const result=ask("picker",el);
        if(result===null){fire(el,"cancel",true);return}
        if(isFile(el)){
            const files=P.setPrototypeOf([],null);
            for(let i=0;i<result.length;i+=4)
                files[files.length]=blob(result[i+3],"fromBytes",result[i+1],result[i],result[i+2]);
            assign(el,new FileList(token,files),files,true);
        }else writeValue(el,result);
        fire(el,"input",true);fire(el,"change",true);
    }
    expose(ip,"showPicker",{__proto__:null,configurable:true,writable:true,value:function(){pick(this)}});
    return {__proto__:null,defaultPick(el){try{pick(el)}catch{}},
        fileList:files=>new FileList(token,files)};
})
