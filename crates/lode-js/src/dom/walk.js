// The iterator reference is a live arena cursor. A TreeWalker deliberately
// keeps its current node even after removal. Filters run outside all borrows.
(function (transfer, track, access, edit) {
    "use strict";
    const N=Node.prototype, D=Document.prototype, C=CharacterData.prototype;
    const def=Object.defineProperty, bind=f=>Function.call.bind(f), call=bind(Function.prototype.call);
    const getter=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
    const type=getter(N,"nodeType"), parent=getter(N,"parentNode");
    const data=getter(C,"data"), slice=bind(String.prototype.slice), str=String;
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
        const left=[],right=[];
        for(let n=this;n;n=parent(n)) left.push(n);
        for(let n=other;n;n=parent(n)) right.push(n);
        while(left.length && right.length && left[left.length-1]===right[right.length-1]){
            left.pop();right.pop();
        }
        if(!left.length)return 4|16;
        if(!right.length)return 2|8;
        for(let n=left.pop();n;n=n.nextSibling) if(n===right[right.length-1])return 4;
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
        const stack=[[this,other]];
        while(stack.length){
            let [a,b]=stack.pop();
            if(type(a)!==type(b)||a.nodeName!==b.nodeName||a.namespaceURI!==b.namespaceURI)return false;
            if(type(a)===1){
                const names=a.getAttributeNames();
                if(names.length!==b.getAttributeNames().length)return false;
                for(const k of names) if(a.getAttribute(k)!==b.getAttribute(k))return false;
            }else if(type(a)===10){
                if(a.publicId!==b.publicId||a.systemId!==b.systemId)return false;
            }else if((type(a)===3||type(a)===8||type(a)===7)&&a.data!==b.data)return false;
            a=a.firstChild;b=b.firstChild;
            while(a && b){stack.push([a,b]);a=a.nextSibling;b=b.nextSibling;}
            if(a||b)return false;
        }
        return true;
    });
    method(D,"importNode",function(n,deep=false){return transfer(this,n,false,!!deep);});
    method(D,"adoptNode",function(n){return transfer(this,n,true);});
    prop(N,"nodeValue",function(){return [3,7,8].includes(type(this))?this.data:null;},
        function(v){if([3,7,8].includes(type(this)))this.data=v??"";});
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
    const previous=getter(N,"previousSibling"),nextText=getter(N,"nextSibling");
    prop(Text.prototype,"wholeText",function(){
        let n=this,p,output="";
        while((p=previous(n))&&type(p)===3)n=p;
        for(;n&&type(n)===3;n=nextText(n)){
            const s=data(n);
            if(output.length+s.length>16777216)throw new Exception("Text limit","QuotaExceededError");
            output+=s;
        }
        return output;
    });
    method(Text.prototype,"splitText",function(offset){
        offset>>>=0;
        const s=data(this);index(s,offset);
        const tail=this.ownerDocument.createTextNode(slice(s,offset)),p=parent(this);
        if(p)p.insertBefore(tail,this.nextSibling);
        edit(this,slice(s,0,offset),offset,s.length-offset,0,tail);
        return tail;
    });
    const NodeFilter={};
    for(const [k,v] of Object.entries({FILTER_ACCEPT:1,FILTER_REJECT:2,FILTER_SKIP:3,SHOW_ALL:4294967295,
        SHOW_ELEMENT:1,SHOW_ATTRIBUTE:2,SHOW_TEXT:4,SHOW_CDATA_SECTION:8,SHOW_ENTITY_REFERENCE:16,
        SHOW_ENTITY:32,SHOW_PROCESSING_INSTRUCTION:64,SHOW_COMMENT:128,SHOW_DOCUMENT:256,
        SHOW_DOCUMENT_TYPE:512,SHOW_DOCUMENT_FRAGMENT:1024,SHOW_NOTATION:2048}))
        def(NodeFilter,k,{__proto__:null,value:v,enumerable:true});
    const states=new WeakMap(),token={};
    function state(obj){const s=get(states,obj);if(!s)throw new Invalid("Illegal invocation");return s;}
    function accept(s,n){
        if(s.active)throw new Exception("Filter is already running","InvalidStateError");
        if(!(s.show & (1<<(type(n)-1))))return 3;
        const f=s.filter;
        if(f===null)return 1;
        s.active=true;
        try{return call(typeof f==="function"?f:f.acceptNode,f,n)&65535;}
        finally{s.active=false;}
    }
    function step(n,root,forward,skip=false){
        if(!forward){
            if(n===root)return null;
            if(!n.previousSibling)return parent(n);
            n=n.previousSibling;
            while(n.lastChild)n=n.lastChild;
            return n;
        }
        if(!skip && n.firstChild)return n.firstChild;
        while(n && n!==root){if(n.nextSibling)return n.nextSibling;n=parent(n);}
        return null;
    }
    function iterate(s,forward){
        let [n,before]=access(s.cursor);
        while(n){
            if(before!==forward)n=step(n,s.root,forward);
            before=!forward;
            if(n && accept(s,n)===1){access(s.cursor,n,before);return n;}
        }
        return null;
    }
    class NodeIterator {
        constructor(t){if(t!==token)throw new Invalid("Illegal constructor");}
        get referenceNode(){return access(state(this).cursor)[0];}
        get pointerBeforeReferenceNode(){return access(state(this).cursor)[1];}
        nextNode(){return iterate(state(this),true);}
        previousNode(){return iterate(state(this),false);}
        detach(){}
    }
    function child(s,forward,sibling){
        const first=forward?"firstChild":"lastChild", next=forward?"nextSibling":"previousSibling";
        let n=s.current;
        if(sibling && n===s.root)return null;
        if(!sibling){n=n[first];if(!n)return null;}
        else if(n[next])n=n[next];
        else n=null;
        let up=s.current;
        for(;;){
            if(n){
                const result=accept(s,n);
                if(result===1)return s.current=n;
                if(result===3 && n[first]){n=n[first];continue;}
                if(n[next]){n=n[next];continue;}
                up=n;
            }
            up=parent(up);
            if(!up || up===s.root || up===s.current || (sibling && accept(s,up)===1))return null;
            n=up[next];
        }
    }
    class TreeWalker {
        constructor(t){if(t!==token)throw new Invalid("Illegal constructor");}
        get currentNode(){return state(this).current;}
        set currentNode(n){type(n);state(this).current=n;}
        parentNode(){
            const s=state(this);
            for(let n=s.current;n && n!==s.root;){
                n=parent(n);if(n && accept(s,n)===1)return s.current=n;
            }
            return null;
        }
        firstChild(){return child(state(this),true,false);}
        lastChild(){return child(state(this),false,false);}
        nextSibling(){return child(state(this),true,true);}
        previousSibling(){return child(state(this),false,true);}
        nextNode(){
            const s=state(this);
            for(let n=step(s.current,s.root,true);n;){
                const r=accept(s,n);
                if(r===1)return s.current=n;
                n=step(n,s.root,true,r===2);
            }
            return null;
        }
        previousNode(){
            const s=state(this);
            let n=s.current;
            while(n && n!==s.root){
                while(n.previousSibling){
                    n=n.previousSibling;
                    let r=accept(s,n);
                    while(r!==2 && n.lastChild){n=n.lastChild;r=accept(s,n);}
                    if(r===1)return s.current=n;
                }
                n=parent(n);
                if(n && accept(s,n)===1)return s.current=n;
            }
            return null;
        }
    }
    for(const K of [TreeWalker,NodeIterator]){
        for(const [name,k] of [["root","root"],["whatToShow","show"],["filter","filter"]])
            prop(K.prototype,name,function(){return state(this)[k];});
        method(D,"create"+K.name,function(root,show=4294967295,filter=null){
            type(root);
            if(filter!==null && typeof filter!=="function" && typeof filter!=="object")throw new Invalid("Expected a filter");
            const obj=new K(token);
            set(states,obj,{root,current:root,show:show>>>0,filter,active:false,cursor:K===NodeIterator?track(root,true):null});
            return obj;
        });
        method(window,K.name,K);
    }
    method(window,"NodeFilter",NodeFilter);
})
