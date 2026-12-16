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
    const insert=bind(N.insertBefore), makeText=bind(D.createTextNode);
    const setData=bind(Object.getOwnPropertyDescriptor(C,"data").set);
    const Exception=DOMException, Invalid=TypeError, min=Math.min;
    function method(p,k,value){def(p,k,{__proto__:null,value,writable:true,configurable:true,enumerable:true});}
    function prop(p,k,get,set){def(p,k,{__proto__:null,get,set,configurable:true,enumerable:true});}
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
    // The lazy iterator and XPath bindings share the original node getters.
    return Object.freeze({__proto__:null,type,parent,first,last,next,previous,call,owner,name,cmp:bind(N.compareDocumentPosition),root:bind(N.getRootNode)});
})
