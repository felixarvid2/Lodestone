// Core node methods used by ranges, editing, transfer and ARIA at install.
(function (transfer, edit) {
    "use strict";
    const N=Node.prototype, D=Document.prototype, C=CharacterData.prototype;
    const def=Object.defineProperty, bind=f=>Function.call.bind(f), call=bind(Function.prototype.call);
    const getter=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
    const type=getter(N,"nodeType"), parent=getter(N,"parentNode");
    const data=getter(C,"data"), slice=bind(String.prototype.slice), str=String;
    const name=getter(N,"nodeName"), first=getter(N,"firstChild"), last=getter(N,"lastChild"),
        previous=getter(N,"previousSibling"), next=getter(N,"nextSibling"), owner=getter(N,"ownerDocument");
    const attributes=bind(Element.prototype.getAttributeNames), attr=bind(Element.prototype.getAttribute);
    const push=bind(Array.prototype.push), pop=bind(Array.prototype.pop), bare=Object.setPrototypeOf;
    const insert=bind(N.insertBefore), makeText=bind(D.createTextNode);
    const setData=bind(Object.getOwnPropertyDescriptor(C,"data").set);
    const Exception=DOMException, Invalid=TypeError, min=Math.min;
    const get=bind(WeakMap.prototype.get), set=bind(WeakMap.prototype.set);
    function method(p,k,value){def(p,k,{__proto__:null,value,writable:true,configurable:true,enumerable:true});}
    function prop(p,k,get,set){def(p,k,{__proto__:null,get,set,configurable:true,enumerable:true});}
    function root(n){let p;while ((p=parent(n))) n=p;return n;}
    const keys=new WeakMap();
    let serial=0;
    function key(n){ if (!get(keys,n)) set(keys,n,++serial); return get(keys,n); }
    function compare(other) {
        type(this); type(other);
        if(this===other)return 0;
        const a=root(this),b=root(other);
        if(a!==b)return 1|32|(key(a)<key(b)?4:2);
        const left=bare([],null),right=bare([],null);
        for(let n=this;n;n=parent(n)) push(left,n);
        for(let n=other;n;n=parent(n)) push(right,n);
        while(left.length && right.length && left[left.length-1]===right[right.length-1]){
            pop(left);pop(right);
        }
        if(!left.length)return 4|16;
        if(!right.length)return 2|8;
        for(let n=pop(left);n;n=next(n)) if(n===right[right.length-1])return 4;
        return 2;
    }
    const positions={DISCONNECTED:1,PRECEDING:2,FOLLOWING:4,CONTAINS:8,CONTAINED_BY:16,IMPLEMENTATION_SPECIFIC:32};
    for(const k of Object.keys(positions))for(const p of [N,Node])
        def(p,"DOCUMENT_POSITION_"+k,{__proto__:null,value:positions[k],enumerable:true});
    method(N,"compareDocumentPosition",compare);
    method(N,"getRootNode",function(){return root(this);});
    prop(N,"isConnected",function(){return type(root(this))===9;});
    method(N,"isSameNode",function(n){return this===n;});
    method(N,"isEqualNode",function(other){
        if(other==null)return false;
        const stack=bare([this,other],null);
        while(stack.length){
            let b=pop(stack),a=pop(stack);
            if(type(a)!==type(b)||name(a)!==name(b)||a.namespaceURI!==b.namespaceURI)return false;
            if(type(a)===1){
                const names=attributes(a);
                if(names.length!==attributes(b).length)return false;
                for(let i=0;i<names.length;i++)if(attr(a,names[i])!==attr(b,names[i]))return false;
            }else if(type(a)===10){
                if(a.publicId!==b.publicId||a.systemId!==b.systemId)return false;
            }else if((type(a)===3||type(a)===8||type(a)===7)&&data(a)!==data(b))return false;
            a=first(a);b=first(b);
            while(a && b){push(stack,a,b);a=next(a);b=next(b);}
            if(a||b)return false;
        }
        return true;
    });
    method(D,"importNode",function(n,deep=false){return transfer(this,n,false,!!deep);});
    method(D,"adoptNode",function(n){return transfer(this,n,true);});
    const character=t=>t===3||t===7||t===8;
    prop(N,"nodeValue",function(){return character(type(this))?data(this):null;},
        function(v){if(character(type(this)))setData(this,v??"");});
    prop(C,"length",function(){return data(this).length;});
    function index(s,offset){
        if(offset>s.length)throw new Exception("Offset is past the end","IndexSizeError");
    }
    function replace(n,offset,count,text){
        offset>>>=0;count>>>=0;text=str(text);
        const s=data(n);
        index(s,offset);
        count=min(count,s.length-offset);
        if(text.length+s.length-count>16777216)throw new Exception("Text is too long","QuotaExceededError");
        edit(n,slice(s,0,offset)+text+slice(s,offset+count),offset,count,text.length);
    }
    method(C,"replaceData",function(i,count,s){replace(this,i,count,s);});
    method(C,"appendData",function(s){replace(this,data(this).length,0,s);});
    method(C,"insertData",function(i,s){replace(this,i,0,s);});
    method(C,"deleteData",function(i,count){replace(this,i,count,"");});
    method(C,"substringData",function(i,count){
        const s=data(this);i>>>=0;index(s,i);return slice(s,i,i+(count>>>0));
    });
    prop(Text.prototype,"wholeText",function(){
        let n=this,p,output="";
        while((p=previous(n))&&type(p)===3)n=p;
        for(;n&&type(n)===3;n=next(n)){
            const s=data(n);
            if(output.length+s.length>16777216)throw new Exception("Text limit","QuotaExceededError");
            output+=s;
        }
        return output;
    });
    method(Text.prototype,"splitText",function(offset){
        offset>>>=0;
        const s=data(this);index(s,offset);
        const tail=makeText(owner(this),slice(s,offset)),p=parent(this);
        if(p)insert(p,tail,next(this));
        edit(this,slice(s,0,offset),offset,s.length-offset,0,tail);
        return tail;
    });
    // The lazy iterator binding needs the original node getters even when
    // the page replaces them before creating its first walker.
    return Object.freeze({__proto__:null,type,parent,first,last,next,previous,call});
})
