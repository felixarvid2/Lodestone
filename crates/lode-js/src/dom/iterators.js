// NodeIterator follows a live arena cursor. TreeWalker deliberately keeps
// its current node after removal. Page filters run outside native borrows.
// Installed on first use with only captured node getters and primordials.
(function(P,share,nodes,track,access){
    "use strict";
    const def=P.defineProperty, get=P.weakMapGet, set=P.weakMapSet;
    const Exception=P.DOMException, Invalid=P.TypeError;
    const type=nodes.type, parent=nodes.parent, first=nodes.first, last=nodes.last,
        next=nodes.next, previous=nodes.previous, call=nodes.call;
    const NodeFilter={};
    const values={__proto__:null,FILTER_ACCEPT:1,FILTER_REJECT:2,FILTER_SKIP:3,SHOW_ALL:4294967295,
        SHOW_ELEMENT:1,SHOW_ATTRIBUTE:2,SHOW_TEXT:4,SHOW_CDATA_SECTION:8,SHOW_ENTITY_REFERENCE:16,
        SHOW_ENTITY:32,SHOW_PROCESSING_INSTRUCTION:64,SHOW_COMMENT:128,SHOW_DOCUMENT:256,
        SHOW_DOCUMENT_TYPE:512,SHOW_DOCUMENT_FRAGMENT:1024,SHOW_NOTATION:2048};
    const keys=P.keys(values);
    for(let i=0;i<keys.length;i++){
        const k=keys[i];
        def(NodeFilter,k,{__proto__:null,value:values[k],enumerable:true});
    }
    const states=new P.WeakMap(),token={};
    function state(obj,kind){
        const s=get(states,obj);
        if(!s||s.kind!==kind)throw new Invalid("Illegal invocation");
        return s;
    }
    function accept(s,n){
        if(s.active)throw new Exception("Filter is already running","InvalidStateError");
        if(!(s.show & (1<<(type(n)-1))))return 3;
        const f=s.filter;
        if(f===null)return 1;
        s.active=true;
        try{return (typeof f==="function"?call(f,undefined,n):call(f.acceptNode,f,n))&65535;}
        finally{s.active=false;}
    }
    function step(n,root,forward,skip=false){
        if(!forward){
            if(n===root)return null;
            if(!previous(n))return parent(n);
            n=previous(n);
            while(last(n))n=last(n);
            return n;
        }
        if(!skip && first(n))return first(n);
        while(n && n!==root){if(next(n))return next(n);n=parent(n);}
        return null;
    }
    function iterate(s,forward){
        const position=access(s.cursor);
        let n=position[0],before=position[1];
        while(n){
            if(before!==forward)n=step(n,s.root,forward);
            before=!forward;
            if(!n)return null;
            const accepted=accept(s,n)===1;
            // Keep the live position repaired by the mutation if a filter
            // moved the candidate out of the subtree during the call.
            if(s.filter!==null&&!nodes.contains(s.root,n))return accepted?n:null;
            if(accepted){access(s.cursor,n,before);return n;}
        }
        return null;
    }
    class NodeIterator {
        constructor(t){if(t!==token)throw new Invalid("Illegal constructor");}
        get referenceNode(){return access(state(this,NodeIterator).cursor)[0];}
        get pointerBeforeReferenceNode(){return access(state(this,NodeIterator).cursor)[1];}
        nextNode(){return iterate(state(this,NodeIterator),true);}
        previousNode(){return iterate(state(this,NodeIterator),false);}
        detach(){state(this,NodeIterator)}
    }
    function child(s,forward,sibling){
        const down=forward?first:last, across=forward?next:previous;
        let n=s.current;
        if(sibling && n===s.root)return null;
        n=sibling?across(n):down(n);
        if(!n&&!sibling)return null;
        let up=s.current;
        for(;;){
            if(n){
                const result=accept(s,n);
                if(result===1)return s.current=n;
                if(result===3 && down(n)){n=down(n);continue;}
                if(across(n)){n=across(n);continue;}
                up=n;
            }
            up=parent(up);
            if(!up || up===s.root || up===s.current || (sibling && accept(s,up)===1))return null;
            n=across(up);
        }
    }
    class TreeWalker {
        constructor(t){if(t!==token)throw new Invalid("Illegal constructor");}
        get currentNode(){return state(this,TreeWalker).current;}
        set currentNode(n){type(n);state(this,TreeWalker).current=n;}
        parentNode(){
            const s=state(this,TreeWalker);
            for(let n=s.current;n && n!==s.root;){
                n=parent(n);if(n && accept(s,n)===1)return s.current=n;
            }
            return null;
        }
        firstChild(){return child(state(this,TreeWalker),true,false);}
        lastChild(){return child(state(this,TreeWalker),false,false);}
        nextSibling(){return child(state(this,TreeWalker),true,true);}
        previousSibling(){return child(state(this,TreeWalker),false,true);}
        nextNode(){
            const s=state(this,TreeWalker);
            for(let n=step(s.current,s.root,true);n;){
                const r=accept(s,n);
                if(r===1)return s.current=n;
                n=step(n,s.root,true,r===2);
            }
            return null;
        }
        previousNode(){
            const s=state(this,TreeWalker);
            let n=s.current;
            while(n && n!==s.root){
                while(previous(n)){
                    n=previous(n);
                    let r=accept(s,n);
                    while(r!==2 && last(n)){n=last(n);r=accept(s,n);}
                    if(r===1)return s.current=n;
                }
                n=parent(n);
                if(n && accept(s,n)===1)return s.current=n;
            }
            return null;
        }
    }
    function method(p,k,value){
        share(p,k,{__proto__:null,value,writable:true,configurable:true,enumerable:true});
    }
    function expose(K,name){
        function prop(key,slot){
            def(K.prototype,key,{__proto__:null,enumerable:true,configurable:true,
                get(){return state(this,K)[slot]}});
        }
        prop("root","root");prop("whatToShow","show");prop("filter","filter");
        method(P.DocumentPrototype,"create"+name,function(root,show=4294967295,filter=null){
            if(type(this)!==9)throw new Invalid("Illegal invocation");
            type(root);
            show=show>>>0;
            if(filter!==null&&typeof filter!=="function"&&typeof filter!=="object")throw new Invalid("Expected a filter");
            const obj=new K(token);
            set(states,obj,{__proto__:null,kind:K,root,current:root,show,filter,active:false,
                cursor:K===NodeIterator?track(root,true):null});
            return obj;
        });
        method(P.global,name,K);
    }
    expose(TreeWalker,"TreeWalker");
    expose(NodeIterator,"NodeIterator");
    method(P.global,"NodeFilter",NodeFilter);
})
