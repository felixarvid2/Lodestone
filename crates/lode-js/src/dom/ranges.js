// The boundary points are in lode_dom. Snapshot the affected subtrees
// before extracting so that live updates cannot change the traversal.
(function (track, access, textRects, paintSelection, paintHighlights, caret) {
    "use strict";
    const states=new WeakMap(), selections=new WeakMap(), token={};
    const bind=f=>Function.call.bind(f), get=bind(WeakMap.prototype.get), set=bind(WeakMap.prototype.set);
    const cmp=bind(Node.prototype.compareDocumentPosition), root=bind(Node.prototype.getRootNode);
    const contains=bind(Node.prototype.contains), dispatch=bind(EventTarget.prototype.dispatchEvent);
    const def=Object.defineProperty, Rect=DOMRect, Exception=DOMException, Invalid=TypeError, E=Event;
    const min=Math.min,max=Math.max, resolve=Promise.resolve.bind(Promise);
    const fail=name=>{throw new Exception(name,name);};
    const owner=n=>n.nodeType===9?n:n.ownerDocument;
    const chars=n=>n.nodeType===3||n.nodeType===8||n.nodeType===7;
    const length=n=>chars(n)?n.data.length:n.childNodes.length;
    function valid(n,x){
        root(n);
        if(n.nodeType===10)fail("InvalidNodeTypeError");
        if(x>length(n))fail("IndexSizeError");
    }
    function index(n){let i=0;while((n=n.previousSibling))++i;return i;}
    function relative(n,after=false){
        if(!n.parentNode)fail("InvalidNodeTypeError");
        return [n.parentNode,index(n)+(after?1:0)];
    }
    function below(n,p){while(n.parentNode!==p)n=n.parentNode;return n;}
    function common(a,b){while(!contains(a,b))a=a.parentNode;return a;}
    function compare(a,x,b,y){
        if(a===b)return x===y?0:x<y?-1:1;
        const order=cmp(a,b);
        if(order&1)fail("WrongDocumentError");
        if(order&16)return index(below(b,a))<x?1:-1;
        if(order&8)return index(below(a,b))<y?-1:1;
        return order&4?-1:1;
    }
    function state(r){const s=get(states,r);if(!s)throw new Invalid("Illegal invocation");return s;}
    const points=r=>access(state(r).handle);
    function changed(s){
        paintSelection(s.doc,s.range?state(s.range).handle:null);
        if(s.queued)return;
        s.queued=true;
        resolve().then(()=>{s.queued=false;dispatch(s.doc,new E("selectionchange"));});
    }
    function assign(r,a,x,b,y){
        const s=state(r),doc=owner(a);
        if(doc!==s.doc){s.handle=track(doc,false);s.doc=doc;}
        access(s.handle,a,x,b,y);
        const sel=get(selections,doc);
        if(sel && state(sel).range===r)changed(state(sel));
    }
    function boundary(r,n,x,end){
        x>>>=0;valid(n,x);
        const [a,i,b,j]=points(r);
        if(root(n)!==root(a)||(end?compare(n,x,a,i)<0:compare(n,x,b,j)>0))assign(r,n,x,n,x);
        else if(end)assign(r,a,i,n,x);
        else assign(r,n,x,b,j);
    }
    function plan([a,x,b,y]){
        const parent=common(a,b);
        if(chars(parent))return [{node:parent,from:x,to:y}];
        if(a===b && x===y)return [];
        const first=a===parent?parent.childNodes[x]:below(a,parent);
        const last=b===parent?parent.childNodes[y]:below(b,parent).nextSibling;
        const items=[];
        for(let n=first;n && n!==last;n=n.nextSibling){
            const left=n===first && a!==parent, right=b!==parent && n.nextSibling===last;
            if(!left && !right)items.push({node:n,whole:true});
            else if(chars(n))items.push({node:n,from:left?x:0,to:right?y:length(n)});
            else items.push({node:n,children:plan([left?a:n,left?x:0,right?b:n,right?y:length(n)])});
        }
        return items;
    }
    function edit(r,mode){
        const p=points(r), [a,x,b,y]=p, doc=owner(a);
        const fragment=mode==="delete"?null:doc.createDocumentFragment();
        if(a===b && x===y)return fragment;
        const items=plan(p);
        if(fragment && items.some(v=>v.node.nodeType===10))fail("HierarchyRequestError");
        const [n,i]=contains(a,b)?[a,x]:relative(below(a,common(a,b)),true);
        function apply(items,out){
            for(const it of items){
                const node=it.node;
                if(it.whole){
                    if(!out)node.parentNode.removeChild(node);
                    else out.appendChild(mode==="clone"?node.cloneNode(true):node);
                }else if(it.children){
                    const copy=out && node.cloneNode(false);
                    if(out)out.appendChild(copy);
                    apply(it.children,copy);
                }else{
                    const count=it.to-it.from;
                    if(out){
                        const copy=node.cloneNode(false);
                        copy.data=node.data.slice(it.from,it.to);
                        out.appendChild(copy);
                    }
                    if(mode!=="clone")node.deleteData(it.from,count);
                }
            }
        }
        apply(items,fragment);
        if(mode!=="clone")assign(r,n,i,n,i);
        return fragment;
    }
    function flatten(entries,fn){
        for(const it of entries){if(it.children)flatten(it.children,fn);else fn(it);}
    }
    class Range {
        constructor(t,doc){
            if(t!==token)doc=document;
            set(states,this,{doc,handle:track(doc,false)});
        }
        get startContainer(){return points(this)[0];}
        get startOffset(){return points(this)[1];}
        get endContainer(){return points(this)[2];}
        get endOffset(){return points(this)[3];}
        get collapsed(){const [a,x,b,y]=points(this);return a===b && x===y;}
        get commonAncestorContainer(){const [a,,b]=points(this);return common(a,b);}
        setStart(n,x){boundary(this,n,x,false);}
        setEnd(n,x){boundary(this,n,x,true);}
        setStartBefore(n){boundary(this,...relative(n),false);}
        setStartAfter(n){boundary(this,...relative(n,true),false);}
        setEndBefore(n){boundary(this,...relative(n),true);}
        setEndAfter(n){boundary(this,...relative(n,true),true);}
        selectNode(n){const [p,i]=relative(n);assign(this,p,i,p,i+1);}
        selectNodeContents(n){valid(n,0);assign(this,n,0,n,length(n));}
        collapse(start=false){
            const [a,x,b,y]=points(this);
            if(start)assign(this,a,x,a,x);else assign(this,b,y,b,y);
        }
        compareBoundaryPoints(how,other){
            how&=65535;
            if(how>3)fail("NotSupportedError");
            const p=points(this),q=points(other),i=how===1||how===2?2:0,j=how>=2?2:0;
            return compare(p[i],p[i+1],q[j],q[j+1]);
        }
        comparePoint(n,x){
            x>>>=0;valid(n,x);
            const [a,i,b,j]=points(this);
            return compare(n,x,a,i)<0?-1:compare(n,x,b,j)>0?1:0;
        }
        isPointInRange(n,x){return root(n)===root(this.startContainer) && this.comparePoint(n,x)===0;}
        intersectsNode(n){
            const [a,i,b,j]=points(this);
            if(root(n)!==root(a))return false;
            if(!n.parentNode)return true;
            const [p,k]=relative(n);
            return compare(p,k,b,j)<0 && compare(p,k+1,a,i)>0;
        }
        cloneContents(){return edit(this,"clone");}
        extractContents(){return edit(this,"extract");}
        deleteContents(){edit(this,"delete");}
        cloneRange(){const r=new Range(token,state(this).doc);assign(r,...points(this));return r;}
        detach(){}
        insertNode(n){
            const [a,x]=points(this), collapsed=this.collapsed;
            if(a.nodeType===8||a.nodeType===7||a===n||contains(n,a)||n.nodeType===9)fail("HierarchyRequestError");
            const text=a.nodeType===3,p=text?a.parentNode:a;
            if(!p)fail("HierarchyRequestError");
            if(owner(n)!==owner(p))fail("WrongDocumentError");
            let ref=text?a.splitText(x):a.childNodes[x]??null;
            if(ref===n)ref=n.nextSibling;
            if(n.parentNode)n.parentNode.removeChild(n);
            const end=(ref?index(ref):length(p))+(n.nodeType===11?length(n):1);
            p.insertBefore(n,ref);
            if(collapsed)this.setEnd(p,end);
        }
        surroundContents(wrapper){
            if([9,10,11].includes(wrapper.nodeType))fail("InvalidNodeTypeError");
            if(plan(points(this)).some(it=>it.children))fail("InvalidStateError");
            const content=this.extractContents();
            wrapper.replaceChildren();
            this.insertNode(wrapper);wrapper.appendChild(content);this.selectNode(wrapper);
        }
        toString(){
            let out="";
            flatten(plan(points(this)),it=>{
                const n=it.node;
                if(n.nodeType!==3 && n.nodeType!==1)return;
                const text=it.whole?n.textContent:n.data.slice(it.from,it.to);
                if(out.length+text.length>16777216)fail("QuotaExceededError");
                out+=text;
            });
            return out;
        }
        getClientRects(){
            const out=[];
            flatten(plan(points(this)),it=>{
                const n=it.node;
                let list;
                if(n.nodeType===1)list=n.getClientRects();
                else if(n.nodeType===3)list=textRects(n,it.from??0,it.to??n.length);
                else return;
                for(let i=0;i<list.length && out.length<16384;++i)out.push(list[i]);
            });
            def(out,"item",{__proto__:null,value:i=>out[i>>>0]??null});return out;
        }
        getBoundingClientRect(){
            const list=this.getClientRects();
            if(!list.length)return new Rect();
            let x=Infinity,y=Infinity,x2=-Infinity,y2=-Infinity;
            for(const r of list){x=min(x,r.left);y=min(y,r.top);x2=max(x2,r.right);y2=max(y2,r.bottom);}
            return new Rect(x,y,x2-x,y2-y);
        }
    }
    for(const [k,v] of Object.entries({START_TO_START:0,START_TO_END:1,END_TO_END:2,END_TO_START:3}))
        for(const p of [Range,Range.prototype])def(p,k,{__proto__:null,value:v,enumerable:true});
    class CaretPosition{
        constructor(t,n,x){
            if(t!==token)throw new Invalid("Illegal constructor");
            def(this,"offsetNode",{__proto__:null,value:n,enumerable:true});
            def(this,"offset",{__proto__:null,value:x,enumerable:true});
        }
        getClientRect(){return textRects(this.offsetNode,this.offset,this.offset)[0]??null}
    }
    install(window,"CaretPosition",CaretPosition);
    install(Document.prototype,"caretPositionFromPoint",function(x,y){
        const p=caret(this,+x,+y);
        return p?new CaretPosition(token,p[0],p[1]):null;
    });
    install(Document.prototype,"caretRangeFromPoint",function(x,y){
        const p=caret(this,+x,+y);if(!p)return null;
        const r=new Range(token,this);assign(r,p[0],p[1],p[0],p[1]);return r;
    });
    class Selection {
        constructor(t,doc){if(t!==token)throw new Invalid("Illegal constructor");set(states,this,{doc,range:null,queued:false});}
        get rangeCount(){return state(this).range?1:0;}
        get anchorNode(){const s=state(this);return (s.backward?s.range?.endContainer:s.range?.startContainer)??null}
        get focusNode(){const s=state(this);return (s.backward?s.range?.startContainer:s.range?.endContainer)??null}
        get anchorOffset(){const s=state(this);return (s.backward?s.range?.endOffset:s.range?.startOffset)??0}
        get focusOffset(){const s=state(this);return (s.backward?s.range?.startOffset:s.range?.endOffset)??0}
        setBaseAndExtent(a,x,b,y){
            const s=state(this);
            if(root(a)!==s.doc||root(b)!==s.doc)return;
            x>>>=0;y>>>=0;valid(a,x);valid(b,y);
            const r=s.range??new Range(token,s.doc);
            s.backward=compare(a,x,b,y)>0;
            if(s.backward)assign(r,b,y,a,x);else assign(r,a,x,b,y);
            s.range=r;changed(s);
        }
        collapseToStart(){
            if(!this.rangeCount)fail("InvalidStateError");
            const r=state(this).range;this.collapse(r.startContainer,r.startOffset);
        }
        collapseToEnd(){
            if(!this.rangeCount)fail("InvalidStateError");
            const r=state(this).range;this.collapse(r.endContainer,r.endOffset);
        }
        containsNode(n,partial=false){
            const s=state(this);if(!s.range||root(n)!==s.doc)return false;
            const [a,x,b,y]=points(s.range);
            return partial?compare(a,x,n,length(n))<0&&compare(n,0,b,y)<0:
                compare(a,x,n,0)<=0&&compare(n,length(n),b,y)<=0;
        }
        modify(alter,direction,unit){
            if(!this.rangeCount||(alter!=="move"&&alter!=="extend"))return;
            const f=direction==="forward"||direction==="right";
            if(!f&&direction!=="backward"&&direction!=="left")return;
            const p=caret(this.focusNode,this.focusOffset,f,String(unit));
            if(!p)return;
            if(alter==="extend")this.extend(p[0],p[1]);
            else this.setBaseAndExtent(p[0],p[1],p[0],p[1]);
        }
        extend(b,y=0){if(!this.rangeCount)fail("InvalidStateError");this.setBaseAndExtent(this.anchorNode,this.anchorOffset,b,y)}
        get isCollapsed(){return state(this).range?.collapsed??true;}
        get type(){return this.rangeCount?(this.isCollapsed?"Caret":"Range"):"None";}
        getRangeAt(i){if((i>>>0)!==0||!this.rangeCount)fail("IndexSizeError");return state(this).range;}
        addRange(r){
            const s=state(this);
            if(!s.range && root(points(r)[0])===s.doc){s.range=r;changed(s);}
        }
        removeAllRanges(){const s=state(this);if(s.range){s.range=null;s.backward=false;changed(s);}}
        empty(){this.removeAllRanges();}
        removeRange(r){if(state(this).range!==r)fail("NotFoundError");this.removeAllRanges();}
        collapse(n,x=0){
            if(n===null){this.removeAllRanges();return;}
            const s=state(this);
            if(root(n)!==s.doc)return;
            x>>>=0;valid(n,x);
            const r=new Range(token,s.doc);
            assign(r,n,x,n,x);s.backward=false;s.range=r;changed(s);
        }
        toString(){return state(this).range?.toString()??"";}
    }
    function selection(){
        if(!get(selections,this))set(selections,this,new Selection(token,this));
        return get(selections,this);
    }
    function install(p,k,value){def(p,k,{__proto__:null,value,writable:true,configurable:true});}
    install(window,"Range",Range);install(window,"Selection",Selection);
    install(Document.prototype,"createRange",function(){return new Range(token,this);});
    install(Document.prototype,"getSelection",selection);
    install(window,"getSelection",selection.bind(document));
    // The paint host gets position tokens or fixed boundary points, ordered
    // by priority and then by registration order. Never hand a token to page JS.
    const fixed=new WeakMap(), groups=new WeakMap(), registry=new Map();
    const push=bind(Array.prototype.push), apply=Reflect.apply, sort=bind(Array.prototype.sort);
    const eachMap=bind(Map.prototype.forEach), eachSet=bind(Set.prototype.forEach);
    // The highlight groups' range sets, the registry and the rows built for the painter are
    // internal: used only through methods taken here, prototype-less and written by index.
    const SetCtor=Set, setHas=bind(Set.prototype.has), setAdd=bind(Set.prototype.add);
    const setDelete=bind(Set.prototype.delete), setClear=bind(Set.prototype.clear);
    const setSize=bind(Object.getOwnPropertyDescriptor(Set.prototype,"size").get);
    const setValues=bind(Set.prototype.values), setEntries=bind(Set.prototype.entries);
    const mapGet=bind(Map.prototype.get), mapHas=bind(Map.prototype.has), mapSet=bind(Map.prototype.set);
    const mapDelete=bind(Map.prototype.delete), mapClear=bind(Map.prototype.clear);
    const mapSize=bind(Object.getOwnPropertyDescriptor(Map.prototype,"size").get);
    const mapEntries=bind(Map.prototype.entries), mapKeys=bind(Map.prototype.keys), mapValues=bind(Map.prototype.values);
    const setPrototype=Object.setPrototypeOf, bareList=()=>setPrototype([],null), toStr=String;
    const add=(a,v)=>{a[a.length]=v};
    const highlightTypes=Object.setPrototypeOf(["highlight","spelling-error","grammar-error"],null);
    function group(h){const s=get(groups,h);if(!s)throw new Invalid("Highlight expected");return s}
    function quota(){fail("QuotaExceededError")}
    function refresh(){
        const rows=bareList(),order=bareList();
        add(rows,document);
        eachMap(registry,(h,key)=>add(order,{__proto__:null,key,group:group(h)}));
        sort(order,(a,b)=>a.group.priority-b.group.priority);
        for(let i=0;i<order.length;i++){
            const item=order[i];
            eachSet(item.group.ranges,r=>{
                const points=get(fixed,r);
                if(points){
                    if(owner(points.a)!==document||owner(points.b)!==document)return;
                    add(rows,item.key);add(rows,null);add(rows,points.a);add(rows,points.x);add(rows,points.b);add(rows,points.y);
                }else if(state(r).doc===document){
                    add(rows,item.key);add(rows,state(r).handle);
                    for(let i=0;i<4;i++)add(rows,null);
                }
            });
        }
        apply(paintHighlights,null,rows);
    }
    class StaticRange {
        constructor(o){
            if(!o||o.startOffset===undefined||o.endOffset===undefined)throw new Invalid("Missing endpoints");
            const a=o.startContainer,b=o.endContainer,x=o.startOffset>>>0,y=o.endOffset>>>0;
            root(a);root(b);
            if(a.nodeType===10||b.nodeType===10)fail("InvalidNodeTypeError");
            set(fixed,this,{__proto__:null,a,x,b,y});
        }
        get startContainer(){return get(fixed,this).a}
        get endContainer(){return get(fixed,this).b}
        get startOffset(){return get(fixed,this).x}
        get endOffset(){return get(fixed,this).y}
        get collapsed(){const p=get(fixed,this);return p.a===p.b&&p.x===p.y}
    }
    function checkRange(r){if(!get(fixed,r)&&!get(states,r)?.handle)throw new Invalid("Range expected")}
    class Highlight extends EventTarget{
        constructor(...args){
            super();
            const ranges=new SetCtor();
            for(let i=0;i<args.length;i++){const r=args[i];checkRange(r);setAdd(ranges,r);if(setSize(ranges)>64)quota();}
            set(groups,this,{__proto__:null,ranges,priority:0,type:"highlight"});
        }
        get priority(){return group(this).priority}
        set priority(n){group(this).priority=n|0;refresh()}
        get type(){return group(this).type}
        set type(t){
            t=toStr(t);
            for(let i=0;i<highlightTypes.length;i++)if(highlightTypes[i]===t)group(this).type=t;
        }
        get size(){return setSize(group(this).ranges)}
        has(r){return setHas(group(this).ranges,r)}
        add(r){
            checkRange(r);
            const s=group(this).ranges;
            if(setHas(s,r))return this;
            if(setSize(s)>=64)quota();
            setAdd(s,r);
            try{refresh()}catch(e){setDelete(s,r);throw e}
            return this;
        }
        delete(r){if(!setDelete(group(this).ranges,r))return false;refresh();return true}
        clear(){setClear(group(this).ranges);refresh()}
        keys(){return this.values()}
        values(){return setValues(group(this).ranges)}
        entries(){return setEntries(group(this).ranges)}
        [Symbol.iterator](){return this.values()}
        forEach(fn,arg){eachSet(group(this).ranges,r=>apply(fn,arg,[r,r,this]))}
    }
    class HighlightRegistry{
        constructor(t){if(t!==token)throw new Invalid("Illegal constructor")}
        get size(){return mapSize(registry)}
        get(k){return mapGet(registry,toStr(k))}
        has(k){return mapHas(registry,toStr(k))}
        set(k,h){
            k=toStr(k);group(h);
            const old=mapGet(registry,k);
            if((!old&&mapSize(registry)>=32)||k.length>128)quota();
            mapSet(registry,k,h);
            try{refresh()}catch(e){if(old)mapSet(registry,k,old);else mapDelete(registry,k);throw e}
            return this;
        }
        delete(k){if(!mapDelete(registry,toStr(k)))return false;refresh();return true}
        clear(){mapClear(registry);refresh()}
        entries(){return mapEntries(registry)}
        keys(){return mapKeys(registry)}
        values(){return mapValues(registry)}
        [Symbol.iterator](){return this.entries()}
        forEach(fn,arg){eachMap(registry,(h,k)=>apply(fn,arg,[h,k,this]))}
    }
    for(const ctor of [StaticRange,Highlight,HighlightRegistry])install(window,ctor.name,ctor);
    if(!window.CSS)install(window,"CSS",{});
    def(window.CSS,"highlights",{__proto__:null,value:new HighlightRegistry(token),configurable:true,enumerable:true});
})
