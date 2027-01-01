// Live boundaries are owned by lode_dom. Build private edit plans before
// touching the tree. The lazy installer uses only the original node operations,
// primordials and immutable captures made before any page script.
(function (P, share, captured, track, access, textRects, paintSelection, paintHighlights, caret, parse) {
    "use strict";
    const K=captured[0],view=captured[1];
    const states=new P.WeakMap(), selections=new P.WeakMap(), selectionStates=new P.WeakMap(), token={};
    const get=P.weakMapGet, set=P.weakMapSet, cmp=K.cmp, root=K.root;
    const contains=K.contains, dispatch=P.dispatchEvent, document=P.page;
    const def=P.defineProperty, Rect=K.Rect, Exception=P.DOMException, Invalid=P.TypeError, E=P.Event;
    const min=K.min,max=K.max, queue=P.queueMicrotask??(async f=>{await 0;f()});
    const push=P.arrayPush, bareList=()=>P.setPrototypeOf([],null);
    const fail=name=>{throw new Exception(name,name);};
    const type=K.type, parent=K.parent, next=K.next;
    const owner=n=>type(n)===9?n:K.owner(n);
    // A CDATA section (4) is a Text node.
    const isText=n=>{const t=type(n);return t===3||t===4;};
    const chars=n=>isText(n)||type(n)===8||type(n)===7;
    const length=n=>chars(n)?K.data(n).length:K.count(K.children(n));
    const child=(n,i)=>K.item(K.children(n),i);
    function valid(n,x){
        if(type(n)===10)fail("InvalidNodeTypeError");
        if(x>length(n))fail("IndexSizeError");
    }
    function index(n){let i=0;while((n=K.previous(n)))++i;return i;}
    function relative(n,after=false){
        const p=parent(n);if(!p)fail("InvalidNodeTypeError");
        return [p,index(n)+(after?1:0)];
    }
    function below(n,p){while(parent(n)!==p)n=parent(n);return n;}
    function common(a,b){while(!contains(a,b))a=parent(a);return a;}
    function compare(a,x,b,y){
        if(a===b)return x===y?0:x<y?-1:1;
        const order=cmp(a,b);
        if(order&1)fail("WrongDocumentError");
        if(order&16)return index(below(b,a))<x?1:-1;
        if(order&8)return index(below(a,b))<y?-1:1;
        return order&4?-1:1;
    }
    function state(r){const s=get(states,r);if(!s)throw new Invalid("Illegal invocation");return s;}
    function selected(s){return get(selectionStates,s)??failReceiver()}
    function failReceiver(){throw new Invalid("Illegal invocation")}
    // An Attr is its own root with length zero. It has a wrapper but no
    // tree slot. Keep charging the live position and collapse its painted
    // extent to the document while both endpoints are on the attribute.
    function points(r){
        const s=state(r);
        return s.attr?[s.attr,0,s.attr,0]:access(s.handle);
    }
    function changed(s){
        paintSelection(s.doc,s.range?state(s.range).handle:null);
        if(s.queued)return;
        s.queued=true;
        queue(()=>{s.queued=false;dispatch(s.doc,new E("selectionchange",{__proto__:null}));});
    }
    function assign(r,a,x,b,y){
        const s=state(r),doc=owner(a);
        if(doc!==s.doc){s.handle=track(doc,false);s.doc=doc;}
        const attr=type(a)===2?a:null;
        if(attr)access(s.handle,doc,0,doc,0);
        else access(s.handle,a,x,b,y);
        s.attr=attr;
        const sel=get(selections,doc);
        if(sel && selected(sel).range===r)changed(selected(sel));
    }
    function boundary(r,n,x,end){
        x>>>=0;valid(n,x);
        const p=points(r),a=p[0],i=p[1],b=p[2],j=p[3];
        if(root(n)!==root(a)||(end?compare(n,x,a,i)<0:compare(n,x,b,j)>0))assign(r,n,x,n,x);
        else if(end)assign(r,a,i,n,x);
        else assign(r,n,x,b,j);
    }
    function beside(r,n,after,end){
        const p=relative(n,after);boundary(r,p[0],p[1],end);
    }
    // The ancestors of `n` up to and including `stop`, which must contain it.
    function chain(n,stop){
        const out=bareList();
        for(let at=n;;at=parent(at)){
            push(out,at);
            if(at===stop)return out;
        }
    }
    // `pathA` and `pathB` are the boundary nodes' ancestor chains at `ia` and `ib`;
    // descending reuses them instead of climbing from each boundary at every level.
    function plan(p,pathA,pathB,ia,ib,ancestor){
        const a=p[0],x=p[1],b=p[2],y=p[3];
        if(!pathA){
            ancestor=common(a,b);
            pathA=chain(a,ancestor);pathB=chain(b,ancestor);
            ia=pathA.length-1;ib=pathB.length-1;
        }
        const items=bareList();
        if(a===b && x===y&&!chars(a))return items;
        if(chars(ancestor)){
            push(items,{__proto__:null,node:ancestor,from:x,to:y});return items;
        }
        const first=ia===0?child(ancestor,x):pathA[ia-1];
        const last=ib===0?child(ancestor,y):next(pathB[ib-1]);
        for(let n=first;n && n!==last;n=next(n)){
            const left=ia>0 && n===first, right=ib>0 && n===pathB[ib-1];
            if(!left && !right)push(items,{__proto__:null,node:n,whole:true});
            else if(chars(n))push(items,{__proto__:null,node:n,from:left?x:0,to:right?y:length(n)});
            else{
                let nia,nib,nanc;
                if(left && right){
                    let s=0;
                    while(s<ia && s<ib && pathA[ia-1-s]===pathB[ib-1-s])s++;
                    nia=ia-s;nib=ib-s;nanc=pathA[nia];
                }else if(left){nia=ia-1;nib=0;nanc=pathA[nia]}
                else{nia=0;nib=ib-1;nanc=pathB[nib]}
                push(items,{__proto__:null,node:n,children:plan(
                    [left?a:n,left?x:0,right?b:n,right?y:length(n)],pathA,pathB,nia,nib,nanc)});
            }
        }
        return items;
    }
    function edit(r,mode){
        const p=points(r),a=p[0],x=p[1],b=p[2],y=p[3],doc=owner(a);
        const fragment=mode==="delete"?null:K.fragment(doc);
        if(a===b && x===y)return fragment;
        const items=plan(p);
        if(fragment)for(let i=0;i<items.length;i++)if(type(items[i].node)===10)fail("HierarchyRequestError");
        const end=contains(a,b)?[a,x]:relative(below(a,common(a,b)),true);
        function apply(items,out){
            for(let i=0;i<items.length;i++){
                const it=items[i],node=it.node;
                if(it.whole){
                    if(!out)K.remove(parent(node),node);
                    else K.append(out,mode==="clone"?K.clone(node,true):node);
                }else if(it.children){
                    const copy=out && K.clone(node,false);
                    if(out)K.append(out,copy);
                    apply(it.children,copy);
                }else{
                    const count=it.to-it.from;
                    if(out){
                        const copy=K.clone(node,false);
                        K.setData(copy,P.cut(K.data(node),it.from,it.to));
                        K.append(out,copy);
                    }
                    if(mode!=="clone")K.deleteData(node,it.from,count);
                }
            }
        }
        apply(items,fragment);
        if(mode!=="clone")assign(r,end[0],end[1],end[0],end[1]);
        return fragment;
    }
    function flatten(entries,fn){
        for(let i=0;i<entries.length;i++){
            const it=entries[i];
            if(it.children)flatten(it.children,fn);else fn(it);
        }
    }
    function collapsed(p){return p[0]===p[2]&&p[1]===p[3]}
    function rectangles(r){
        const out=bareList();
        flatten(plan(points(r)),it=>{
            const n=it.node;
            let list;
            if(type(n)===1)list=view().fragments(n);
            else if(isText(n))list=textRects(n,it.from??0,it.to??length(n));
            else return;
            for(let i=0;i<list.length&&out.length<16384;i++)push(out,list[i]);
        });
        return out;
    }
    // The boundary points of a live or a static range.
    function ends(o){const s=get(fixed,o);return s?[s.a,s.x,s.b,s.y]:points(o);}
    class AbstractRange {
        constructor(t){if(t!==token)throw new Invalid("Illegal constructor");}
        get startContainer(){return ends(this)[0];}
        get startOffset(){return ends(this)[1];}
        get endContainer(){return ends(this)[2];}
        get endOffset(){return ends(this)[3];}
        get collapsed(){return collapsed(ends(this));}
    }
    class Range extends AbstractRange {
        constructor(t,doc){
            super(token);
            if(t!==token)doc=document;
            set(states,this,{__proto__:null,doc,attr:null,handle:track(doc,false)});
        }
        get commonAncestorContainer(){const p=points(this);return common(p[0],p[2]);}
        setStart(n,x){boundary(this,n,x,false);}
        setEnd(n,x){boundary(this,n,x,true);}
        setStartBefore(n){beside(this,n,false,false);}
        setStartAfter(n){beside(this,n,true,false);}
        setEndBefore(n){beside(this,n,false,true);}
        setEndAfter(n){beside(this,n,true,true);}
        selectNode(n){const p=relative(n);assign(this,p[0],p[1],p[0],p[1]+1);}
        selectNodeContents(n){valid(n,0);assign(this,n,0,n,length(n));}
        collapse(start=false){
            const p=points(this),i=start?0:2;
            assign(this,p[i],p[i+1],p[i],p[i+1]);
        }
        compareBoundaryPoints(how,other){
            how&=65535;
            if(how>3)fail("NotSupportedError");
            const p=points(this),q=points(other),i=how===1||how===2?2:0,j=how>=2?2:0;
            return compare(p[i],p[i+1],q[j],q[j+1]);
        }
        comparePoint(n,x){
            x>>>=0;
            const q=points(this),a=q[0],i=q[1],b=q[2],j=q[3];
            if(root(n)!==root(a))fail("WrongDocumentError");
            valid(n,x);
            return compare(n,x,a,i)<0?-1:compare(n,x,b,j)>0?1:0;
        }
        isPointInRange(n,x){return root(n)===root(this.startContainer) && this.comparePoint(n,x)===0;}
        intersectsNode(n){
            const q=points(this),a=q[0],i=q[1],b=q[2],j=q[3];
            if(root(n)!==root(a))return false;
            if(!parent(n))return true;
            const r=relative(n),p=r[0],k=r[1];
            return compare(p,k,b,j)<0 && compare(p,k+1,a,i)>0;
        }
        cloneContents(){return edit(this,"clone");}
        extractContents(){return edit(this,"extract");}
        deleteContents(){edit(this,"delete");}
        cloneRange(){const r=new Range(token,state(this).doc),p=points(this);assign(r,p[0],p[1],p[2],p[3]);return r;}
        detach(){}
        insertNode(n){
            const value=points(this),a=value[0],x=value[1];
            if(type(a)===2||type(n)===2||type(a)===8||type(a)===7||a===n||contains(n,a)||type(n)===9)fail("HierarchyRequestError");
            const text=isText(a),p=text?parent(a):a;
            if(!p)fail("HierarchyRequestError");
            if(owner(n)!==owner(p))fail("WrongDocumentError");
            let ref=text?K.split(a,x):child(a,x);
            if(ref===n)ref=next(n);
            if(parent(n))K.remove(parent(n),n);
            const end=(ref?index(ref):length(p))+(type(n)===11?length(n):1);
            K.insert(p,n,ref);
            if(collapsed(value))boundary(this,p,end,true);
        }
        createContextualFragment(markup){
            const start=points(this)[0];
            if(!arguments.length)throw new Invalid("Missing markup");
            return parse(type(start)===2?owner(start):start,markup);
        }
        surroundContents(wrapper){
            const t=type(wrapper);
            if(t===9||t===10||t===11)fail("InvalidNodeTypeError");
            if(t===2||type(points(this)[0])===2)fail("HierarchyRequestError");
            const items=plan(points(this));
            for(let i=0;i<items.length;i++)if(items[i].children)fail("InvalidStateError");
            const content=edit(this,"extract");
            K.replace(wrapper);
            insertNode(this,wrapper);K.append(wrapper,content);
            const p=relative(wrapper);assign(this,p[0],p[1],p[0],p[1]+1);
        }
        toString(){
            let out="";
            flatten(plan(points(this)),it=>{
                const n=it.node;
                if(!isText(n) && type(n)!==1)return;
                const text=it.whole?K.text(n):P.cut(K.data(n),it.from,it.to);
                if(out.length+text.length>16777216)fail("QuotaExceededError");
                out+=text;
            });
            return out;
        }
        getClientRects(){
            return view().rectList(rectangles(this));
        }
        getBoundingClientRect(){
            const list=rectangles(this);
            if(!list.length)return new Rect();
            let x=Infinity,y=Infinity,x2=-Infinity,y2=-Infinity;
            for(let i=0;i<list.length;i++){
                const r=K.rectData(list[i]);
                x=min(x,r.left);y=min(y,r.top);x2=max(x2,r.right);y2=max(y2,r.bottom);
            }
            return new Rect(x,y,x2-x,y2-y);
        }
    }
    const insertNode=P.uncurry(Range.prototype.insertNode), stringifyRange=P.uncurry(Range.prototype.toString);
    const constants=["START_TO_START","START_TO_END","END_TO_END","END_TO_START"];
    for(let i=0;i<constants.length;i++){
        const d={__proto__:null,value:i,enumerable:true};
        def(Range,constants[i],d);def(Range.prototype,constants[i],d);
    }
    class CaretPosition{
        constructor(t,n,x){
            if(t!==token)throw new Invalid("Illegal constructor");
            carets(this,{__proto__:null,offsetNode:n,offset:x});
        }
        getClientRect(){
            const c=carets(this);if(!c)throw new Invalid("Illegal invocation");
            const a=textRects(c.offsetNode,c.offset,c.offset);return a.length?a[0]:null;
        }
    }
    const carets=P.fields(CaretPosition.prototype,["offsetNode","offset"]);
    install(P.global,"CaretPosition",CaretPosition);
    install(P.DocumentPrototype,"caretPositionFromPoint",function(x,y){
        const p=caret(this,+x,+y);
        return p?new CaretPosition(token,p[0],p[1]):null;
    });
    install(P.DocumentPrototype,"caretRangeFromPoint",function(x,y){
        const p=caret(this,+x,+y);if(!p)return null;
        const r=new Range(token,this);assign(r,p[0],p[1],p[0],p[1]);return r;
    });
    function endpoint(obj,focus,offset){
        const s=selected(obj);
        return s.range?points(s.range)[(s.backward!==focus?2:0)+offset]:undefined;
    }
    class Selection {
        constructor(t,doc){if(t!==token)throw new Invalid("Illegal constructor");set(selectionStates,this,{__proto__:null,doc,range:null,backward:false,queued:false});}
        get rangeCount(){return selected(this).range?1:0;}
        get direction(){
            const s=selected(this);
            return !s.range||collapsed(points(s.range))?"none":s.backward?"backward":"forward";
        }
        setPosition(node,offset=0){
            if(!arguments.length)throw new Invalid("Missing node");
            collapse(this,node,offset);
        }
        selectAllChildren(node){
            const s=selected(this);
            if(type(node)===10)fail("InvalidNodeTypeError");
            if(root(node)!==s.doc)return;
            const r=new Range(token,s.doc);
            assign(r,node,0,node,K.count(K.children(node)));
            s.backward=false;s.range=r;changed(s);
        }
        deleteFromDocument(){
            const r=selected(this).range;
            if(r)edit(r,"delete");
        }
        get anchorNode(){return endpoint(this,false,0)??null}
        get focusNode(){return endpoint(this,true,0)??null}
        get anchorOffset(){return endpoint(this,false,1)??0}
        get focusOffset(){return endpoint(this,true,1)??0}
        // The older names of WebKit.
        get baseNode(){return this.anchorNode}
        get baseOffset(){return this.anchorOffset}
        get extentNode(){return this.focusNode}
        get extentOffset(){return this.focusOffset}
        setBaseAndExtent(a,x,b,y){
            const s=selected(this);
            if(root(a)!==s.doc||root(b)!==s.doc)return;
            x>>>=0;y>>>=0;valid(a,x);valid(b,y);
            const r=s.range??new Range(token,s.doc);
            s.backward=compare(a,x,b,y)>0;
            if(s.backward)assign(r,b,y,a,x);else assign(r,a,x,b,y);
            s.range=r;changed(s);
        }
        collapseToStart(){
            if(!this.rangeCount)fail("InvalidStateError");
            const p=points(selected(this).range);this.collapse(p[0],p[1]);
        }
        collapseToEnd(){
            if(!this.rangeCount)fail("InvalidStateError");
            const p=points(selected(this).range);this.collapse(p[2],p[3]);
        }
        containsNode(n,partial=false){
            const s=selected(this);if(!s.range||root(n)!==s.doc)return false;
            const p=points(s.range),a=p[0],x=p[1],b=p[2],y=p[3];
            return partial?compare(a,x,n,length(n))<0&&compare(n,0,b,y)<0:
                compare(a,x,n,0)<=0&&compare(n,length(n),b,y)<=0;
        }
        modify(alter,direction,unit){
            if(!this.rangeCount||(alter!=="move"&&alter!=="extend"))return;
            const f=direction==="forward"||direction==="right";
            if(!f&&direction!=="backward"&&direction!=="left")return;
            const p=caret(this.focusNode,this.focusOffset,f,P.String(unit));
            if(!p)return;
            if(alter==="extend")this.extend(p[0],p[1]);
            else this.setBaseAndExtent(p[0],p[1],p[0],p[1]);
        }
        extend(b,y=0){if(!this.rangeCount)fail("InvalidStateError");this.setBaseAndExtent(this.anchorNode,this.anchorOffset,b,y)}
        get isCollapsed(){const r=selected(this).range;return !r||collapsed(points(r));}
        get type(){return this.rangeCount?(this.isCollapsed?"Caret":"Range"):"None";}
        getRangeAt(i){if((i>>>0)!==0||!this.rangeCount)fail("IndexSizeError");return selected(this).range;}
        addRange(r){
            const s=selected(this);
            if(!s.range && root(points(r)[0])===s.doc){s.range=r;changed(s);}
        }
        removeAllRanges(){const s=selected(this);if(s.range){s.range=null;s.backward=false;changed(s);}}
        empty(){this.removeAllRanges();}
        removeRange(r){if(selected(this).range!==r)fail("NotFoundError");this.removeAllRanges();}
        collapse(n,x=0){
            if(n===null){this.removeAllRanges();return;}
            const s=selected(this);
            if(root(n)!==s.doc)return;
            x>>>=0;valid(n,x);
            const r=new Range(token,s.doc);
            assign(r,n,x,n,x);s.backward=false;s.range=r;changed(s);
        }
        toString(){const r=selected(this).range;return r?stringifyRange(r):"";}
    }
    function selection(){
        if(type(this)!==9)failReceiver();
        if(!get(selections,this))set(selections,this,new Selection(token,this));
        return get(selections,this);
    }
    function install(p,k,value){share(p,k,{__proto__:null,value,writable:true,configurable:true});}
    install(P.global,"Range",Range);install(P.global,"Selection",Selection);
    install(P.DocumentPrototype,"createRange",function(){return new Range(token,this);});
    install(P.DocumentPrototype,"getSelection",selection);
    install(P.global,"getSelection",P.bind(selection,document));
    // The paint host gets position tokens or fixed boundary points, ordered
    // by priority and then by registration order. Never hand a token to page JS.
    const fixed=new P.WeakMap(), groups=new P.WeakMap(), registry=new P.Map();
    const apply=P.reflectApply, sort=P.sort;
    const eachMap=K.eachMap, eachSet=K.eachSet;
    const SetCtor=K.Set, setHas=K.setHas, setAdd=K.setAdd;
    const setDelete=K.setDelete, setClear=K.setClear, setSize=K.setSize;
    const setValues=K.setValues, setEntries=K.setEntries;
    const mapGet=P.mapGet, mapHas=P.mapHas, mapSet=P.mapSet;
    const mapDelete=P.mapDelete, mapClear=P.mapClear, mapSize=K.mapSize;
    const mapEntries=K.mapEntries, mapKeys=K.mapKeys, mapValues=K.mapValues;
    const toStr=P.String, add=(a,v)=>push(a,v);
    const highlightTypes=P.setPrototypeOf(["highlight","spelling-error","grammar-error"],null);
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
    class StaticRange extends AbstractRange {
        constructor(o){
            super(token);
            if(!o)throw new Invalid("Missing endpoints");
            const b=o.endContainer,end=o.endOffset;
            if(end===undefined)throw new Invalid("Missing end offset");
            const y=end>>>0,a=o.startContainer,start=o.startOffset;
            if(start===undefined)throw new Invalid("Missing start offset");
            const x=start>>>0;
            root(a);root(b);
            if(type(a)===2||type(b)===2||type(a)===10||type(b)===10)fail("InvalidNodeTypeError");
            set(fixed,this,{__proto__:null,a,x,b,y});
        }
    }
    function checkRange(r){if(!get(fixed,r)&&!get(states,r)?.handle)throw new Invalid("Range expected")}
    class Highlight extends P.EventTarget{
        constructor(...args){
            const target=K.construct(P.EventTarget,[],new.target);
            const ranges=new SetCtor();
            for(let i=0;i<args.length;i++){const r=args[i];checkRange(r);setAdd(ranges,r);if(setSize(ranges)>64)quota();}
            set(groups,target,{__proto__:null,ranges,priority:0,type:"highlight"});
            return target;
        }
        get priority(){return group(this).priority}
        set priority(n){group(this).priority=n|0;refresh()}
        get type(){return group(this).type}
        set type(t){
            const s=group(this);
            t=toStr(t);
            for(let i=0;i<highlightTypes.length;i++)if(highlightTypes[i]===t)s.type=t;
        }
        get size(){return setSize(group(this).ranges)}
        has(r){return setHas(group(this).ranges,r)}
        add(r){
            const s=group(this).ranges;
            checkRange(r);
            if(setHas(s,r))return this;
            if(setSize(s)>=64)quota();
            setAdd(s,r);
            try{refresh()}catch(e){setDelete(s,r);throw e}
            return this;
        }
        delete(r){if(!setDelete(group(this).ranges,r))return false;refresh();return true}
        clear(){setClear(group(this).ranges);refresh()}
        values(){return setValues(group(this).ranges)}
        entries(){return setEntries(group(this).ranges)}
        forEach(fn,arg){
            const ranges=group(this).ranges;
            if(typeof fn!=="function")throw new Invalid("Expected callback");
            eachSet(ranges,r=>apply(fn,arg,[r,r,this]));
        }
    }
    // One registry per realm. The exposed object is the receiver, not the
    // backing Map and not an arbitrary inheritor of the interface prototype.
    function currentRegistry(o){
        if(o!==exposedRegistry)throw new Invalid("HighlightRegistry expected");
        return registry;
    }
    class HighlightRegistry{
        constructor(t){if(t!==token)throw new Invalid("Illegal constructor")}
        get size(){return mapSize(currentRegistry(this))}
        get(k){return mapGet(currentRegistry(this),toStr(k))}
        has(k){return mapHas(currentRegistry(this),toStr(k))}
        set(k,h){
            const entries=currentRegistry(this);
            k=toStr(k);group(h);
            const old=mapGet(entries,k);
            if((!old&&mapSize(entries)>=32)||k.length>128)quota();
            mapSet(entries,k,h);
            try{refresh()}catch(e){if(old)mapSet(entries,k,old);else mapDelete(entries,k);throw e}
            return this;
        }
        delete(k){if(!mapDelete(currentRegistry(this),toStr(k)))return false;refresh();return true}
        clear(){mapClear(currentRegistry(this));refresh()}
        entries(){return mapEntries(currentRegistry(this))}
        keys(){return mapKeys(currentRegistry(this))}
        values(){return mapValues(currentRegistry(this))}
        forEach(fn,arg){
            const entries=currentRegistry(this);
            if(typeof fn!=="function")throw new Invalid("Expected callback");
            eachMap(entries,(h,k)=>apply(fn,arg,[h,k,this]));
        }
    }
    const exposedRegistry=new HighlightRegistry(token);
    function alias(p,key,value){def(p,key,{__proto__:null,value,configurable:true,writable:true})}
    alias(Highlight.prototype,"keys",Highlight.prototype.values);
    alias(Highlight.prototype,P.iterator,Highlight.prototype.values);
    alias(HighlightRegistry.prototype,P.iterator,HighlightRegistry.prototype.entries);
    install(P.global,"AbstractRange",AbstractRange);
    install(P.global,"StaticRange",StaticRange);
    install(P.global,"Highlight",Highlight);
    install(P.global,"HighlightRegistry",HighlightRegistry);
    share(P.css,"highlights",{__proto__:null,value:exposedRegistry,configurable:true,enumerable:true});
    // Private editing operations. An editor snapshot must be read again
    // after dispatching beforeinput. The live range may have moved or been
    // replaced by the listener. Never expose a boundary handle to a caller.
    const select=P.uncurry(Selection.prototype.setBaseAndExtent);
    const collapse=P.uncurry(Selection.prototype.collapse);
    const live=()=>selected(P.reflectApply(selection,document,[]));
    const current=()=>live().range;
    function snapshot(){
        const s=live();
        if(!s.range)return null;
        const p=points(s.range);
        return {__proto__:null,start:p[0],startOffset:p[1],end:p[2],endOffset:p[3],
            anchor:p[s.backward?2:0],anchorOffset:p[s.backward?3:1],
            focus:p[s.backward?0:2],focusOffset:p[s.backward?1:3],collapsed:collapsed(p)};
    }
    function text(){
        const s=get(selections,document);
        const r=s&&selected(s).range;
        return r?stringifyRange(r):"";
    }
    return P.freeze({__proto__:null,nodes:K,text,snapshot,
        place(a,x,b=a,y=x){select(P.reflectApply(selection,document,[]),a,x,b,y)},
        collapse(n,x){collapse(P.reflectApply(selection,document,[]),n,x)},
        erase(){const r=current();if(r)edit(r,"delete")},
        extract(n,x,block){
            const r=new Range(token,document);
            boundary(r,n,x,false);
            boundary(r,block,length(block),true);
            return edit(r,"extract");
        }
    });
})
