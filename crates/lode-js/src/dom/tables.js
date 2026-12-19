// Private collection and tree operations keep row edits independent of
// the visible prototypes. All insertions still use Node.insertBefore.
(function(P,share,C,list,htmlName,index){
    "use strict";
    const table=C.table,section=C.section,row=C.row,cell=C.cell;
    const first=C.first,next=C.next,insert=C.insert,remove=C.remove,item=C.item,size=C.length;
    const Exception=P.DOMException,Invalid=P.TypeError;
    const isSection=name=>name==="thead"||name==="tbody"||name==="tfoot";
    function require(p,o){
        const tag=htmlName(o);
        const valid=p===table?tag==="table":p===section?isSection(tag):
            p===row?tag==="tr":tag==="td"||tag==="th";
        if(!valid)throw new Invalid("Illegal invocation");
        return o;
    }
    function prop(p,k,read,write){
        share(p,k,{__proto__:null,configurable:true,enumerable:true,
            get:function(){return read(require(p,this))},
            set:write?function(v){write(require(p,this),v)}:undefined
        });
    }
    function method(p,k,value){
        share(p,k,{__proto__:null,value,enumerable:true,configurable:true,writable:true});
    }
    function live(p,k,kind){
        const cache=new P.WeakMap();
        function current(o){
            let result=P.weakMapGet(cache,o);
            if(!result){result=list(o,kind);P.weakMapSet(cache,o,result)}
            return result;
        }
        prop(p,k,current);
        return current;
    }
    function presentation(p,key,empty=false){
        const name=P.lower(key);
        prop(p,key,el=>P.attr(el,name)??"",(el,v)=>{
            if(typeof v==="symbol")throw new Invalid("Expected string");
            P.attribute(el,name,empty&&v===null?"":v);
        });
    }
    presentation(table,"align");presentation(table,"bgColor",true);
    presentation(table,"cellPadding",true);presentation(table,"cellSpacing",true);
    function aligned(p){
        presentation(p,"align");presentation(p,"vAlign");
    }
    aligned(section);aligned(row);presentation(row,"bgColor",true);
    aligned(cell);presentation(cell,"bgColor",true);
    const rows=live(table,"rows",3),sectionRows=live(section,"rows",4);
    const bodies=live(table,"tBodies",5),cells=live(row,"cells",6);
    const make=(o,tag)=>P.createElement(C.owner(o),tag);
    const name=o=>C.type(o)===1?htmlName(o):null;
    function child(t,tag){
        for(let n=first(t);n;n=next(n))if(name(n)===tag)return n;
        return null;
    }
    function lastBody(t){
        const list=bodies(t),n=size(list);
        return n?item(list,n-1):null;
    }
    function place(t,tag,e){
        let ref=null;
        if(tag==="caption")ref=first(t);
        if(tag==="thead"){
            ref=first(t);
            while(ref){
                const k=name(ref);
                if(C.type(ref)===1&&k!=="caption"&&k!=="colgroup")break;
                ref=next(ref);
            }
        }
        if(tag==="tbody"){
            const body=lastBody(t);
            if(body)ref=next(body);
        }
        return insert(t,e,ref);
    }
    function part(key,suffix,tag){
        prop(table,key,t=>child(t,tag),(t,e)=>{
            if(e!=null&&htmlName(e)!==tag)throw new Exception("Wrong table section","HierarchyRequestError");
            const old=child(t,tag);
            if(e===old)return;
            // Keep the old section if insertion fails, including wrong-
            // document, hierarchy and depth errors.
            if(e!=null)place(t,tag,e);
            if(old)remove(old);
        });
        method(table,"create"+suffix,function(){
            const t=require(table,this);
            return child(t,tag)??place(t,tag,make(t,tag));
        });
        method(table,"delete"+suffix,function(){
            const e=child(require(table,this),tag);
            if(e)remove(e);
        });
    }
    part("caption","Caption","caption");part("tHead","THead","thead");part("tFoot","TFoot","tfoot");
    method(table,"createTBody",function(){
        const t=require(table,this);return place(t,"tbody",make(t,"tbody"));
    });
    prop(row,"rowIndex",o=>index(o,3));
    prop(row,"sectionRowIndex",o=>index(o,4));
    prop(cell,"cellIndex",o=>index(o,6));
    function edits(p,items,suffix,tag){
        method(p,"insert"+suffix,function(i=-1){
            const o=require(p,this);
            i|=0;
            const list=items(o),n=size(list);
            if(i< -1||i>n)throw new Exception("Invalid index","IndexSizeError");
            const ref=i===-1||i===n?null:item(list,i),node=make(o,tag);
            let parent=o;
            if(p===table){
                parent=n?C.parent(ref??item(list,n-1)):lastBody(o);
                if(!parent){
                    const body=make(o,"tbody");
                    insert(body,node,null);
                    insert(o,body,null);
                    return node;
                }
            }
            return insert(parent,node,ref);
        });
        method(p,"delete"+suffix,function(i){
            const o=require(p,this);
            if(!arguments.length)throw new Invalid("Expected index");
            i|=0;
            const list=items(o),n=size(list);
            if(i===-1){if(!n)return;i=n-1}
            if(i<0||i>=n)throw new Exception("Invalid index","IndexSizeError");
            remove(item(list,i));
        });
    }
    edits(table,rows,"Row","tr");edits(section,sectionRows,"Row","tr");edits(row,cells,"Cell","td");
    function span(key,max){
        const name=P.lower(key);
        prop(cell,key,el=>{
            const value=P.attr(el,name);
            if(value===null)return 1;
            // parseInt also skips non-HTML whitespace such as NBSP.
            const m=P.regexpExec(/^[\t\n\f\r ]*([+-]?)([0-9]+)/,value);
            if(!m)return 1;
            const n=C.parseInt(m[2],10);
            if(!n)return key==="rowSpan"?0:1;
            return m[1]==="-"?1:C.min(n,max);
        },(el,v)=>P.attribute(el,name,v>>>0));
    }
    span("colSpan",1000);span("rowSpan",65534);
    function reflect(key){prop(cell,key,el=>P.attr(el,key)??"",(el,v)=>P.attribute(el,key,v))}
    reflect("headers");reflect("abbr");
    prop(cell,"scope",el=>{
        const v=P.lower(P.attr(el,"scope")??"");
        return v==="row"||v==="col"||v==="rowgroup"||v==="colgroup"?v:"";
    },(el,v)=>P.attribute(el,"scope",v));
})
