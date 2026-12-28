// External response bytes reach this module only through linkText, which
// returns the text of a <link> sheet when the core attests that its final
// (post-redirect) result is origin-clean, and null otherwise (SecurityError).
// A mutation of a clean link sheet hands the new rules to the core (linkRules),
// which checks the sheet is still clean and applies it at the next rendering update.
// Installed lazily (lazy.rs): until the function returns, read built-ins only
// from the primordials record `P`, define on shared objects only through
// `share`, use descriptors without prototype and index own elements instead
// of iterating. At call time too, internal objects (state records, rule
// arrays, the adoptedStyleSheets target, a rule's inner style declaration)
// reach only built-ins from `P`: state records and internal arrays have no
// prototype, and no method is called on them (see JS_BINDINGS.md).
installFeatures=>(function (P, share, split, adopt, linkText, pageParts,property,ownerKind,keyText,adoptShadow,sheetText,importFields,scopeParts,styleStamp,changeStyle,joinTexts,linkRules,cssomText,mediaList,counterFields,pageStyle,featureFields,splitNestedBody,nestedSelector,registerPropertyHook,styleMap) {
    "use strict";
    const sheetsByObject=new P.WeakMap(),rulesByObject=new P.WeakMap();
    const mediaByObject=new P.WeakMap(),ruleLists=new P.WeakMap(),sheetLists=new P.WeakMap();
    const links=new P.WeakMap(), lists=new P.WeakMap(), adopted=new P.WeakMap();
    const get=P.weakMapGet, set=P.weakMapSet;
    const define=P.defineProperty, str=P.String, own=P.hasOwn, setProto=P.setPrototypeOf;
    const rget=P.reflectGet, rset=P.reflectSet, rdef=P.reflectDefineProperty, rdel=P.reflectDeleteProperty;
    const apply=P.reflectApply;
    const Exception=P.DOMException, Invalid=P.TypeError, ProxyCtor=P.Proxy, token={__proto__:null};
    const fail=name=>{throw new Exception(name,name);};
    function record(map,o){
        const s=get(map,o);
        if(!s)throw new Invalid("Illegal invocation");
        return s;
    }
    const sheetState=o=>record(sheetsByObject,o);
    function state(o,kind){
        const s=record(rulesByObject,o);
        if(kind!==undefined&&(kind===CSSGroupingRule?!grouping(s.kind):s.kind!==kind))
            throw new Invalid("Incompatible CSS rule");
        return s;
    }
    const prop=(o,k,get,set)=>share(o,k,{__proto__:null,get,set,enumerable:true,configurable:true});
    const expose=(k,value)=>share(P.global,k,{__proto__:null,value,writable:true,configurable:true});
    // Internal arrays have no prototype: a read past the end or a write of a new index runs no
    // page code. They are changed only by index (push, insertAt, removeAt).
    const array=()=>setProto([],null);
    const push=(a,v)=>{a[a.length]=v;};
    // A dense private array with a null prototype cannot run an indexed getter or a species
    // constructor while its elements move, which the engine does in one go. (Style libraries put
    // each new rule in the middle of thousands.)
    function insertAt(a,i,v){
        if(i<a.length)P.arraySplice(a,i,0,v);
        else a[i]=v;
    }
    function removeAt(a,i){
        const v=a[i];
        P.arraySplice(a,i,1);
        return v;
    }
    function includes(a,v){for(let i=0;i<a.length;i++)if(a[i]===v)return true;return false;}
    // A rule object, made without running a constructor: `super(...)` in a derived class
    // calls whatever the page made its parent, which must not get the state record.
    function make(Class,s){
        const target=setProto({},Class.prototype);
        const o=s.type===7?indexed(target,k=>s.rules[k>>>0],()=>s.rules.length):target;
        set(rulesByObject,o,s);
        return o;
    }
    const isIndex=k=>typeof k==="string" && k!=="4294967295" && str(k>>>0)===k;
    const cap=s=>{if(s.length>2097152)fail("QuotaExceededError");return s;};
    // Web IDL indexed properties are live and read-only. The ordinary
    // own keys still belong to the public target, including page expandos.
    function indexed(target,item,length){
        return new ProxyCtor(target,{__proto__:null,
            get(t,k,r){return isIndex(k)?item(k):rget(t,k,r);},
            has(t,k){return isIndex(k)?item(k)!==undefined:k in t;},
            getOwnPropertyDescriptor(t,k){
                if(!isIndex(k)){
                    const d=P.getOwnPropertyDescriptor(t,k);
                    return d?setProto(d,null):undefined;
                }
                const value=item(k);
                return value===undefined?undefined:{__proto__:null,value,enumerable:true,configurable:true,writable:false};
            },
            ownKeys(t){
                const keys=array(),extra=P.reflectOwnKeys(t),n=length();
                for(let i=0;i<n;i++)push(keys,str(i));
                for(let i=0;i<extra.length;i++)push(keys,extra[i]);
                return keys;
            },
            defineProperty(t,k,d){return !isIndex(k)&&rdef(t,k,setProto(d,null));},
            set(t,k,v,r){return !isIndex(k)&&rset(t,k,v,r);},
            deleteProperty(t,k){return isIndex(k)?item(k)===undefined:rdel(t,k);},
            preventExtensions(){return false;}
        });
    }
    class CSSRuleList {
        constructor(){throw new Invalid("Illegal constructor");}
        get length(){return record(ruleLists,this).items().length;}
        item(i){
            const s=record(ruleLists,this);
            if(!arguments.length)throw new Invalid("Expected an index");
            const j=i>>>0;
            return s.items()[j]??null;
        }
        [P.iterator](){return P.arrayValues(record(ruleLists,this).items());}
    }
    class StyleSheetList {
        constructor(){throw new Invalid("Illegal constructor")}
        get length(){return record(sheetLists,this).items().length}
        item(i){
            const s=record(sheetLists,this);
            if(!arguments.length)throw new Invalid("Expected an index");
            const j=i>>>0;
            return s.items()[j]??null;
        }
        [P.iterator](){return P.arrayValues(record(sheetLists,this).items())}
    }
    function list(Class,items){
        const target=setProto({},Class.prototype);
        const obj=indexed(target,k=>items()[k>>>0],()=>items().length);
        set(Class===CSSRuleList?ruleLists:sheetLists,obj,{__proto__:null,items});return obj;
    }
    // The child rule array of a rule; style rules without nested rules get one on demand.
    function rulesArray(s){return s.rules??(s.rules=array());}
    function rulesList(s){
        if(!s.list){const r=rulesArray(s);s.list=list(CSSRuleList,()=>r);}
        return s.list;
    }
    // Canonical declaration block text, or "" when no declaration is valid.
    function canonicalDeclarations(text){return cssomText("style",text);}
    function makeNestedDeclarations(s,parent,depth,text,ns){
        const info={__proto__:null,sheet:s,parent,type:0,head:"",body:text,depth,kind:CSSNestedDeclarations,text:null,ns};
        return make(CSSNestedDeclarations,info);
    }
    // The split of a nested block: [whole, flat items] (see split_nested in sheets.rs).
    function nestedParts(source){
        const r=splitNestedBody(cap(source));
        if(r===null)throw new Exception("QuotaExceededError","Stylesheet limit exceeded");
        return r;
    }
    const nestedAt={__proto__:null,media:1,supports:1,container:1,layer:1,"starting-style":1,scope:1};
    function buildNestedRule(kind,head,body,s,parent,depth,strict,ns){
        if(kind===""){
            if(body===null){if(strict)fail("SyntaxError");return array();}
            return parse(head+" { "+body+" }",s,parent,depth,strict,ns,true);
        }
        if(!own(nestedAt,kind)||body===null){
            if(strict)fail("SyntaxError");
            return array();
        }
        return parse(head+" { "+body+" }",s,parent,depth,strict,ns,true);
    }
    // The body of a style rule: declarations before the first nested rule stay in its style,
    // and nested rules plus later declaration runs become its cssRules (CSS Nesting 1 §5).
    function parseStyleBody(info,rule,s,childDepth,ns){
        const body=info.body;
        if(body===null||body.indexOf("{")<0){info.rules=null;return;}
        const split=nestedParts(body),flat=split[1];
        let anyRule=false;
        for(let i=0;i<flat.length;i+=4)if(flat[i]!==0){anyRule=true;break;}
        if(!anyRule){info.rules=null;return;}
        let own="",start=0;
        if(flat.length>=4&&flat[0]===0){own=flat[1];start=4;}
        const children=array();
        for(let i=start;i<flat.length;i+=4){
            if(flat[i]===0){
                const canonical=canonicalDeclarations(flat[i+1]);
                if(canonical)push(children,makeNestedDeclarations(s,rule,childDepth,canonical,ns));
            }else{
                if(childDepth>=16)fail("QuotaExceededError");
                const built=buildNestedRule(flat[i+1],flat[i+2],flat[i+3],s,rule,childDepth,false,ns);
                for(let j=0;j<built.length;j++)push(children,built[j]);
            }
        }
        info.body=own;
        info.rules=children;
        info.list=null;
    }
    // The body of a group rule nested inside a style rule: every declaration run is a nested
    // declarations rule child (CSS Nesting 1 §3.3, §5).
    function parseGroupStyleBody(source,s,parent,childDepth,ns,strict){
        const split=nestedParts(source);
        if(strict&&!split[0])fail("SyntaxError");
        const flat=split[1],out=array();
        for(let i=0;i<flat.length;i+=4){
            if(flat[i]===0){
                const canonical=canonicalDeclarations(flat[i+1]);
                if(canonical)push(out,makeNestedDeclarations(s,parent,childDepth,canonical,ns));
            }else{
                if(childDepth>=16)fail("QuotaExceededError");
                const built=buildNestedRule(flat[i+1],flat[i+2],flat[i+3],s,parent,childDepth,false,ns);
                for(let j=0;j<built.length;j++)push(out,built[j]);
            }
        }
        return out;
    }
    function acceptsNested(s){
        return s.kind===CSSStyleRule||(s.styleContext===true&&grouping(s.kind));
    }
    function parseNestedInsert(source,s,parent,childDepth,ns){
        if(childDepth>=16)fail("QuotaExceededError");
        const split=nestedParts(source);
        if(!split[0])fail("SyntaxError");
        const flat=split[1];
        if(flat.length!==4)fail("SyntaxError");
        if(flat[0]===0){
            const canonical=canonicalDeclarations(flat[1]);
            if(!canonical)fail("SyntaxError");
            return [makeNestedDeclarations(s,parent,childDepth,canonical,ns)];
        }
        const kind=flat[1];
        if(flat[3]===null||(kind!==""&&!own(nestedAt,kind)))fail("SyntaxError");
        return buildNestedRule(kind,flat[2],flat[3],s,parent,childDepth,true,ns);
    }
    function queries(o){return mediaList(record(mediaByObject,o).read());}
    function setMedia(o,value){
        const s=record(mediaByObject,o);
        s.write(mediaList(value===null?"":cap(str(value)))[0]);
    }
    function editMedia(o,args,remove){
        const s=record(mediaByObject,o);
        if(!args.length)throw new Invalid("Expected a medium");
        const query=cap(str(args[0]));
        const next=mediaList(s.read(),query,remove);
        if(next!==null)s.write(next);
    }
    class MediaList {
        constructor(t,read,write){
            if(t!==token)throw new Invalid("Illegal constructor");
            // Index lookups and enumeration see the current list, even
            // after direct edits to the owner's media attribute.
            const item=k=>{
                const q=mediaList(read()),j=(k>>>0)+1;
                return j<q.length?q[j]:undefined;
            };
            const list=indexed(this,item,()=>mediaList(read()).length-1);
            set(mediaByObject,list,{__proto__:null,read,write});
            return list;
        }
        get mediaText(){return queries(this)[0];}
        set mediaText(v){setMedia(this,v);}
        get length(){return queries(this).length-1;}
        item(i){
            const s=record(mediaByObject,this);
            if(!arguments.length)throw new Invalid("Expected an index");
            const j=(i>>>0)+1,q=mediaList(s.read());
            return j<q.length?q[j]:null;
        }
        appendMedium(medium){editMedia(this,arguments,false);}
        deleteMedium(medium){editMedia(this,arguments,true);}
        [P.iterator](){record(mediaByObject,this);return P.arrayValues(this);}
        toString(){return queries(this)[0];}
    }
    // The text of each enabled sheet of `sheets`, after checking that each is a constructed
    // sheet of `doc`.
    function styles(doc,sheets){
        if(sheets.length>64)fail("QuotaExceededError");
        const values=array();
        for(let i=0;i<sheets.length;i++){
            const s=sheetState(sheets[i]);
            if(!s.constructed || s.doc!==doc)fail("NotAllowedError");
            if(!s.disabled)push(values,sheetCSS(s));
        }
        return values;
    }
    // The text of a constructed sheet as the engine applies it.
    function sheetCSS(s){
        if(s.disabled)return "";
        return cap(s.mediaText?"@media "+s.mediaText+" { "+s.css+" }":s.css);
    }
    // Every component of a kind usually adopts one sheet: the engine keeps its text once, under
    // the number the sheet gets when a shadow root first adopts it.
    let sheetNumber=0;
    function attach(root,sheets){
        if(sheets.length>64)fail("QuotaExceededError");
        const doc=P.ownerDocument(root),numbers=array();
        for(let i=0;i<sheets.length;i++){
            const s=sheetState(sheets[i]);
            if(!s.constructed || s.doc!==doc)fail("NotAllowedError");
            if(!s.number){
                sheetText(sheetNumber+1,sheetCSS(s));
                s.number=++sheetNumber;
            }
            push(numbers,s.number);
        }
        adoptShadow(root,numbers);
    }
    // Applies `sheets` to a document or a shadow root, once all of them are checked.
    const install=(root,shadow,sheets)=>shadow?attach(root,sheets):adopt(root,styles(root,sheets));
    // Whether a <style> element still has the sheet `s`: another text gives it a new one.
    const current=s=>s.stamp!==null && styleStamp(s.owner)===s.stamp;
    // Applies a change to the list `s.rules`: from `at` on `gone` rules went and `rule` (if any)
    // came. Without `at` anything may have changed.
    function change(s,at,gone,rule){
        const style=s.owner && !s.external;
        // The rules of an old sheet apply to nothing.
        if(style && !current(s))return;
        const texts=array(),all=at===undefined || s.texts===null;
        if(all){
            at=0;
            gone=null;
            for(let i=0;i<s.rules.length;i++)push(texts,serialize(state(s.rules[i])));
        }else if(rule)push(texts,serialize(state(rule)));
        if(style){
            // The core keeps them.
            changeStyle(s.owner,s.stamp,at,gone,texts);
            s.texts=true;
            return;
        }
        const kept=s.texts;
        s.texts=null;
        if(s.external){
            // The core rechecks: the link may have changed to a sheet that is not clean.
            const now=linkRules(kept,at,gone,texts,s.owner);
            if(now===null)fail("SecurityError");
            s.texts=now[0];
            s.mark=now[1];
            // Only the core has the text. Another one after it is new here.
            s.last=null;
            return;
        }
        const joined=joinTexts(kept,at,gone,texts);
        const previous=s.css;
        s.css=joined[1];
        try{
            const a=get(adopted,s.doc);
            if(a && includes(a.list,s.sheet))
                adopt(s.doc,styles(s.doc,a.list),s.number,s.number?sheetCSS(s):null);
            else if(s.number)sheetText(s.number,sheetCSS(s));
        }catch(e){s.css=previous;throw e;}
        s.texts=joined[0];
    }
    // Applies a change inside of `rule`; `undo` takes it back when it is refused.
    function edit(rule,undo){
        const s=state(rule).sheet;
        let top=rule;
        for(let r=rule;r!==null;r=state(r).parent){state(r).text=null;top=r;}
        for(let i=0;i<s.rules.length;i++){
            if(s.rules[i]!==top)continue;
            try{change(s,i,1,top);}
            catch(e){
                undo();
                for(let r=rule;r!==null;r=state(r).parent)state(r).text=null;
                throw e;
            }
            return;
        }
    }
    // A removed group keeps its children, their parentRule links and
    // namespace bindings. It must not retain the old sheet or send any
    // future edits to it. Parsed rule nesting is bounded by parse().
    function detach(rule,orphan,root){
        const r=state(rule);
        if(root)r.parent=null;
        r.sheet=orphan;
        if(r.rules)for(let i=0;i<r.rules.length;i++)detach(r.rules[i],orphan,false);
    }
    function detachedContext(s){
        return {__proto__:null,doc:s.doc,constructed:s.constructed,sheet:null,rules:array()};
    }
    function detachList(s,rules){
        const orphan=detachedContext(s);
        for(let i=0;i<rules.length;i++)detach(rules[i],orphan,true);
    }
    function refresh(s){
        if(s.external){
            const given=linkText(s.owner,s.mark);
            if(given===null)fail("SecurityError");
            if(given===true)return s.rules;
            const css=given[0];
            if(s.last!==css){
                const old=s.rules;
                s.rules=parse(css,s,null,0,false);
                detachList(s,old);
                s.last=css;
                s.texts=null;
            }
            s.mark=given[1];
            return s.rules;
        }
        if(!s.constructed && s.last===null && current(s)){
            s.rules=parse(s.owner.textContent,s,null,0,false);
            s.last="";
        }
        return s.rules;
    }
    class CSSRule {
        constructor(){throw new Invalid("Illegal constructor");}
        get parentStyleSheet(){return state(this).sheet.sheet;}
        get parentRule(){return state(this).parent;}
        get type(){return state(this).type;}
        get cssText(){return presentation(state(this));}
    }
    // Only the public getters use this spelling. The source written back to
    // the engine (serialize below) must be unaffected by reading a rule.
    const prelude=s=>s.type===4?"@media "+queries(s.media)[0]:s.type===8?s.head:
        s.nested?cssomText("nestedprelude",s.head,s.ns):cssomText("prelude",s.head,s.ns);
    function declarations(s){
        if(s.kind===CSSNestedDeclarations)return cssomText("style",s.body);
        if(s.type===5)return cssomText("font",s.body);
        if(s.kind===CSSPropertyRule)return cssomText("property",s.body);
        if(s.type===6||s.type===9)return s.page?pageStyle("text","","","",s.body,s.page)[1]:cssomText("page",s.body);
        if(s.type===8)return cssomText("frame",s.body);
        if(s.type===1)return cssomText("style",s.body);
        return s.body;
    }
    function presentation(s){
        if(s.kind===CSSNestedDeclarations)return cap(declarations(s));
        if(s.type===3)return s.fields[3];
        if(s.type===14)return features.text(s);
        if(s.type===10)return s.fields[2];
        if(s.type===11)return cap(s.fields[0]+" { "+(s.fields[1]?s.fields[1]+" ":"")+"}");
        const head=prelude(s);
        if(s.body===null)return cap(head+";");
        if(s.kind===CSSStyleRule&&s.rules&&s.rules.length){
            const lines=array();
            let total=head.length+4;
            const own=declarations(s);
            if(own){push(lines,own);total+=own.length+3;}
            for(let i=0;i<s.rules.length;i++){
                const child=presentation(state(s.rules[i]));
                if(child==="")continue;
                total+=child.length+3;
                if(total>2097152)fail("QuotaExceededError");
                push(lines,child);
            }
            let out=head+" {";
            for(let i=0;i<lines.length;i++)out+="\n  "+lines[i];
            return cap(out+"\n}");
        }
        if(s.rules){
            const children=array();
            let total=head.length;
            for(let i=0;i<s.rules.length;i++){
                const child=presentation(state(s.rules[i]));
                if(child==="")continue;
                total+=child.length;
                if(total>2097152)fail("QuotaExceededError");
                push(children,child);
            }
            if(s.type===6)return cssomText("pageRules",head,children,declarations(s));
            return cssomText(s.type===7?"frames":"group",head,children);
        }
        const body=declarations(s);
        return cap(head+" { "+(body?body+" ":"")+"}");
    }
    function serialize(s){
        return s.text??(s.text=written(s));
    }
    function written(s){
        if(s.kind===CSSNestedDeclarations)return declarations(s);
        if(s.body===null)return s.head+";";
        if(s.kind===CSSStyleRule&&s.rules){
            const own=declarations(s),kids=text(s.rules);
            const body=own?(kids?own+"\n"+kids:own):kids;
            return s.head+" { "+(body?body+" ":"")+"}";
        }
        const own=s.body;
        // A page rule has its own declarations and then its margin rules.
        const body=s.type===6?own+" "+text(s.rules):s.rules?text(s.rules):own;
        return s.head+" { "+body+" }";
    }
    function text(rules){
        let out="";
        for(let i=0;i<rules.length;i++)out+=(i?"\n":"")+serialize(state(rules[i]));
        return out;
    }
    // The members of the inner declaration that are read with it as receiver (and the methods
    // bound to it); every other name is read with the public object as receiver, so that a page
    // accessor (on Object.prototype, a symbol, `constructor`) never receives the inner one.
    const members={__proto__:null,length:1,cssText:1,getPropertyValue:1,getPropertyPriority:1,
        setProperty:2,removeProperty:2,item:1};
    function declaration(rule,kind){
        const s=state(rule,kind);
        if(s.style)return s.style;
        if(s.type===6||s.type===9){
            s.style=P.ruleStyle(rule,(op,name,value,priority)=>{
                // Read the body after conversion: it may edit this same rule.
                const key=cap(str(name)),v=cap(str(value)),p=cap(str(priority)),old=s.body;
                const prior=s.page,change=pageStyle(op,key,v,p,old,prior);
                s.page=change[2];
                if(change[0]!==null && change[0]!==old){
                    s.body=change[0];
                    edit(rule,()=>{s.body=old;s.page=prior;});
                }
                return change[1];
            });
            return s.style;
        }
        // Reuse the engine's CSSStyleDeclaration parser and property mapping.
        const holder=P.createElement(s.sheet.doc,"span"), style=P.styleOf(holder);
        style.cssText=s.body;
        function write(fn){
            const old=style.cssText;
            const result=fn();
            const body=s.body, next=style.cssText;
            if(old===next)return result;
            s.body=next;
            edit(rule,()=>{s.body=body;style.cssText=old;});
            return result;
        }
        s.style=new ProxyCtor(style,{__proto__:null,
            get(t,k,r){
                if(k==="parentRule")return rule;
                if(k==="cssText")return declarations(s);
                if(typeof k==="string"?k==="constructor" || !own(members,k) && k in P.ObjectPrototype:k!==P.iterator)
                    return rget(t,k,r);
                const v=rget(t,k,t);
                if(typeof v!=="function")return v;
                if(members[k]===2)return (...args)=>write(()=>apply(v,t,args));
                return P.bind(v,t);
            },
            set(t,k,v){write(()=>{t[k]=v;});return true;}
        });
        return s.style;
    }
    class CSSGroupingRule extends CSSRule {
        get cssRules(){return rulesList(state(this,CSSGroupingRule));}
        insertRule(rule,i=0){return insert(state(this,CSSGroupingRule).sheet,this,rule,i);}
        deleteRule(i){remove(state(this,CSSGroupingRule).sheet,this,i);}
    }
    class CSSStyleRule extends CSSGroupingRule {
        get selectorText(){return prelude(state(this,CSSStyleRule));}
        set selectorText(v){
            const s=state(this,CSSStyleRule),parts=split(cap(str(v)+" {}"),false,false,s.ns,false,false,s.nested)[0];
            if(parts.length!==4 || parts[0] || parts[3]!==true)return;
            replaceHead(this,s,parts[1]);
        }
        get style(){return declaration(this,CSSStyleRule);}
        set style(value){declaration(this,CSSStyleRule).cssText=value;}
        get styleMap(){return styleMap(this,declaration(this,CSSStyleRule));}
    }
    const features=installFeatures(P,CSSRule,state,edit,featureFields,cap,fail);
    const CSSFontFeatureValuesRule=features.CSSFontFeatureValuesRule;
    class CSSCounterStyleRule extends CSSRule {}
    const counterKeys=["name","system","symbols","additive-symbols","negative","prefix","suffix","pad","range","fallback","speak-as"];
    for(let i=0;i<counterKeys.length;i++){
        const key=counterKeys[i];
        const attr=key==="additive-symbols"?"additiveSymbols":key==="speak-as"?"speakAs":key;
        define(CSSCounterStyleRule.prototype,attr,{__proto__:null,enumerable:true,configurable:true,
            get(){return state(this,CSSCounterStyleRule).fields[i+2];},
            set(value){
                const s=state(this,CSSCounterStyleRule),v=cap(str(value));
                const old=s.fields,head=s.head,body=s.body;
                const proposal=counterFields(head,body,key,v);
                if(!proposal || proposal[i+2]===old[i+2])return;
                s.fields=proposal;s.head=proposal[0];s.body=proposal[1];
                edit(this,()=>{s.fields=old;s.head=head;s.body=body;});
            }
        });
    }
    class CSSNamespaceRule extends CSSRule {
        get prefix(){return state(this,CSSNamespaceRule).fields[0];}
        get namespaceURI(){return state(this,CSSNamespaceRule).fields[1];}
    }
    class CSSImportRule extends CSSRule {
        get href(){return state(this,CSSImportRule).fields[0];}
        get layerName(){return state(this,CSSImportRule).fields[1];}
        get media(){
            const s=state(this,CSSImportRule);
            if(!s.media)s.media=new MediaList(token,()=>s.fields[2],()=>fail("NoModificationAllowedError"));
            return s.media;
        }
        get styleSheet(){state(this,CSSImportRule);return null;}
    }
    // Font descriptors are read-only here. Keep direct access on the
    // same specified-value path as getPropertyValue, including URLs.
    const fontNames=[
        ["src","src"],["font-family","fontFamily"],["font-display","fontDisplay"],
        ["font-weight","fontWeight"],["font-style","fontStyle"],["font-stretch","fontStretch"],
        ["unicode-range","unicodeRange"],["font-feature-settings","fontFeatureSettings"],
        ["font-variation-settings","fontVariationSettings"],["font-variant","fontVariant"],
        ["size-adjust","sizeAdjust"],["ascent-override","ascentOverride"],
        ["descent-override","descentOverride"],["line-gap-override","lineGapOverride"]
    ];
    class CSSFontFaceRule extends CSSRule {
        get style(){
            const s=state(this,CSSFontFaceRule);
            if(s.descriptors)return s.descriptors;
            const body=s.body;
            const style={
                cssText:declarations(s),getPropertyValue(k){
                    return cssomText("font",body,cap(str(k)));
                },setProperty(){fail("NoModificationAllowedError");},removeProperty(){fail("NoModificationAllowedError");}
            };
            for(let i=0;i<fontNames.length;i++){
                const name=fontNames[i][0],alias=fontNames[i][1];
                const d={__proto__:null,enumerable:true,get:()=>cssomText("font",body,name)};
                define(style,name,d);
                if(alias!==name)define(style,alias,d);
            }
            s.descriptors=P.freeze(style);
            return s.descriptors;
        }
    }
    function replaceHead(rule,s,head){
        const old=s.head;
        s.head=head;
        edit(rule,()=>{s.head=old;});
    }
    class CSSKeyframeRule extends CSSRule {
        get keyText(){return state(this,CSSKeyframeRule).head;}
        set keyText(value){
            const s=state(this,CSSKeyframeRule),head=keyText(cap(str(value)));
            if(head===null)fail("SyntaxError");
            replaceHead(this,s,head);
        }
        get style(){return declaration(this,CSSKeyframeRule);}
        set style(value){declaration(this,CSSKeyframeRule).cssText=value;}
    }
    function findFrame(s,key){
        const head=keyText(cap(str(key)));
        for(let i=s.rules.length-1;i>=0;i--)if(state(s.rules[i]).head===head)return i;
        return -1;
    }
    class CSSKeyframesRule extends CSSRule {
        get name(){return keyText(P.cut(state(this,CSSKeyframesRule).head,10),1);}
        set name(value){
            const s=state(this,CSSKeyframesRule),name=keyText(str(value),2);
            if(name===null)fail("QuotaExceededError");
            replaceHead(this,s,"@keyframes "+name);
        }
        get cssRules(){return state(this,CSSKeyframesRule).list;}
        get length(){return state(this,CSSKeyframesRule).rules.length;}
        findRule(key){
            const s=state(this,CSSKeyframesRule),i=findFrame(s,key);
            return i<0?null:s.rules[i];
        }
        deleteRule(key){
            const s=state(this,CSSKeyframesRule),i=findFrame(s,key);
            if(i>=0)remove(s.sheet,this,i);
        }
        appendRule(rule){
            const s=state(this,CSSKeyframesRule),source=cap(str(rule));
            try{insert(s.sheet,this,source,s.rules.length);}
            catch(e){if(e.name!=="SyntaxError")throw e;}
        }
    }
    function condition(s){
        if(s.kind===CSSMediaRule)return queries(s.media)[0];
        if(s.kind===CSSSupportsRule)return P.trim(P.cut(prelude(s),9));
        if(s.kind===CSSContainerRule)return P.trim(P.cut(prelude(s),10));
        throw new Invalid("Incompatible CSS condition");
    }
    class CSSConditionRule extends CSSGroupingRule{
        get conditionText(){return condition(state(this))}
    }
    class CSSMediaRule extends CSSConditionRule{
        get media(){return state(this,CSSMediaRule).media}
        set media(value){setMedia(state(this,CSSMediaRule).media,value);}
    }
    class CSSSupportsRule extends CSSConditionRule{}
    class CSSLayerBlockRule extends CSSGroupingRule{
        get name(){return state(this,CSSLayerBlockRule).head.slice(6).trim()}
    }
    class CSSLayerStatementRule extends CSSRule{
        get nameList(){return P.freeze(state(this,CSSLayerStatementRule).head.slice(6).split(",").map(x=>x.trim()))}
    }
    class CSSContainerRule extends CSSConditionRule{
        get containerName(){const f=state(this,CSSContainerRule).fields;return f.length===2?f[0]:""}
        get containerQuery(){const f=state(this,CSSContainerRule).fields;return f.length===2?f[1]:""}
        get conditions(){
            const s=state(this,CSSContainerRule);
            if(!s.conditions){
                // Entries are ordinary mutable dictionaries. Only the list
                // is frozen and neither is used to evaluate the query.
                const a=[],f=s.fields;
                for(let i=0;i<f.length;i+=2)P.defineProperty(a,i/2,{__proto__:null,
                    value:{name:f[i],query:f[i+1]},enumerable:true,writable:true,configurable:true});
                s.conditions=P.freeze(a);
            }
            return s.conditions;
        }
    }
    class CSSStartingStyleRule extends CSSGroupingRule{}
    class CSSScopeRule extends CSSGroupingRule{
        get start(){return state(this,CSSScopeRule).scope[0]}
        get end(){return state(this,CSSScopeRule).scope[1]}
    }
    class CSSNestedDeclarations extends CSSRule {
        get style(){return declaration(this,CSSNestedDeclarations);}
        set style(value){declaration(this,CSSNestedDeclarations).cssText=value;}
    }
    class CSSPageRule extends CSSGroupingRule{
        get selectorText(){return P.trim(P.cut(prelude(state(this,CSSPageRule)),5))}
        set selectorText(v){
            const s=state(this,CSSPageRule),head="@page "+P.trim(cap(str(v)));
            const parts=split(cap(head+" {}"),false,false)[0];
            if(parts.length===4 && parts[0]==="page" && parts[3] && parts[1]===P.trim(head))
                replaceHead(this,s,parts[1]);
        }
        get style(){return declaration(this,CSSPageRule)}
        set style(value){declaration(this,CSSPageRule).cssText=value;}
    }
    class CSSMarginRule extends CSSRule{
        get name(){return state(this,CSSMarginRule).name}
        get style(){return declaration(this,CSSMarginRule)}
        set style(value){declaration(this,CSSMarginRule).cssText=value;}
    }
    class CSSPropertyRule extends CSSRule{
        get name(){return state(this,CSSPropertyRule).descriptors[0]}
        get syntax(){return state(this,CSSPropertyRule).descriptors[1]}
        get inherits(){return state(this,CSSPropertyRule).descriptors[2]}
        get initialValue(){return state(this,CSSPropertyRule).descriptors[3]}
    }
    const groupings=[CSSGroupingRule,CSSMediaRule,CSSSupportsRule,CSSLayerBlockRule,CSSContainerRule,CSSPageRule,CSSStartingStyleRule,CSSScopeRule,CSSStyleRule];
    const grouping=Class=>{for(let i=0;i<groupings.length;i++)if(groupings[i]===Class)return true;return false;};
    const classes=new P.Map();
    P.mapSet(classes,"supports",[CSSSupportsRule,12]);P.mapSet(classes,"container",[CSSContainerRule,0]);
    P.mapSet(classes,"layer",[CSSLayerBlockRule,0]);P.mapSet(classes,"page",[CSSPageRule,6]);
    P.mapSet(classes,"media",[CSSMediaRule,4]);
    P.mapSet(classes,"font-feature-values",[CSSFontFeatureValuesRule,14]);
    P.mapSet(classes,"counter-style",[CSSCounterStyleRule,11]);
    P.mapSet(classes,"namespace",[CSSNamespaceRule,10]);
    P.mapSet(classes,"import",[CSSImportRule,3]);P.mapSet(classes,"font-face",[CSSFontFaceRule,5]);
    P.mapSet(classes,"property",[CSSPropertyRule,0]);P.mapSet(classes,"starting-style",[CSSStartingStyleRule,0]);P.mapSet(classes,"scope",[CSSScopeRule,0]);P.mapSet(classes,"keyframes",[CSSKeyframesRule,7]);
    function parse(css,s,parent,depth,strict,ns=strict?s.rules.ns:null,inStyle=false){
        if(depth>16)fail("QuotaExceededError");
        const keyframe=parent!==null && state(parent).type===7;
        const margin=parent!==null && state(parent).type===6;
        const parsed=split(cap(css),strict,!strict&&!keyframe,ns,parent!==null,margin,inStyle),parts=parsed[0],out=array();
        out.ns=parsed[1];
        for(let i=0;i<parts.length;i+=4){
            const name=parts[i],head=parts[i+1],body=parts[i+2];
            if(!keyframe && (!parts[i+3] || !head)){
                if(strict)fail("SyntaxError");
                continue;
            }
            if(!keyframe && name===""){
                const marker=parts[i+3];
                if(marker==="keep" && strict)fail("SyntaxError");
                const copies=typeof marker==="number"?marker:1;
                for(let j=0;j<copies;j++){
                    const info={__proto__:null,sheet:s,parent,type:1,head,body,depth,kind:CSSStyleRule,text:null,ns:out.ns,nested:inStyle,invalidSelector:marker==="keep",styleContext:inStyle,rules:null,list:null};
                    const rule=make(CSSStyleRule,info);
                    if(body!==null)parseStyleBody(info,rule,s,depth+1,out.ns);
                    push(out,rule);
                }
                continue;
            }
            if(strict && parent && !margin && !keyframe && parts.length===4 &&
                (name==="namespace" || (name==="import" && body===null && importFields(head)!==null)))
                fail("HierarchyRequestError");
            if(name==="import" && (s.constructed||parent)){
                if(strict)fail("SyntaxError");
                continue;
            }
            const spec=margin?[CSSMarginRule,9]:keyframe?[CSSKeyframeRule,8]:name==="layer"&&body===null?
                [CSSLayerStatementRule,0]:P.mapGet(classes,name)??[CSSRule,0];
            const Class=spec[0],type=spec[1];
            if(Class===CSSRule && name!=="font-palette-values" && name!=="position-try" && name!=="-webkit-keyframes"){
                if(strict)fail("SyntaxError");
                continue;
            }
            const info={__proto__:null,sheet:s,parent,type,head,body,depth,kind:Class,text:null,ns:out.ns};
            if(Class===CSSContainerRule)info.fields=parts[i+3];
            if(margin){info.name=name;info.head="@"+name;}
            if(Class===CSSNamespaceRule)info.fields=parts[i+3];
            if(Class===CSSCounterStyleRule){
                info.fields=body===null?null:counterFields(head,body);
                if(!info.fields){if(strict)fail("SyntaxError");continue;}
            }
            if(Class===CSSImportRule){
                info.fields=body===null?importFields(head):null;
                if(!info.fields){if(strict)fail("SyntaxError");continue;}
            }
            if(keyframe){
                info.head=keyText(head);
                if(body===null||info.head===null){if(strict)fail("SyntaxError");continue;}
            }
            if(type===7&&keyText(P.cut(head,10),1)===null){if(strict)fail("SyntaxError");continue;}
            if(Class===CSSPropertyRule){
                info.descriptors=body===null?null:property(P.trim(P.cut(head,9)),body,false);
                if(!info.descriptors){if(strict)fail("SyntaxError");continue}
            }
            if(Class===CSSScopeRule){
                let nested=false, styleNested=false;
                for(let p=parent;p!==null;p=state(p).parent){
                    const k=state(p).kind;
                    if(k===CSSStyleRule){styleNested=true;break;}
                    if(k===CSSScopeRule){nested=true;break;}
                }
                const kind=nested?1:(styleNested?2:0);
                info.scope=body===null?null:scopeParts(P.trim(P.cut(head,6)),kind,out.ns);
                if(!info.scope){if(strict)fail("SyntaxError");continue}
            }
            const rule=make(Class,info);
            if(type===14&&!features.init(rule,info)){if(strict)fail("SyntaxError");continue;}
            // Not `instanceof`: a page may give the exposed classes a `Symbol.hasInstance`.
            if(grouping(Class)||type===7){
                if(body===null){if(strict)fail("SyntaxError");continue;}
                const page=type===6?pageParts(body):null;
                if(page)info.body=page[0];
                if(inStyle&&type!==6&&type!==7){
                    info.styleContext=true;
                    info.rules=parseGroupStyleBody(page?page[1]:body,s,rule,depth+1,out.ns,false);
                }else{
                    info.styleContext=inStyle;
                    info.rules=parse(page?page[1]:body,s,rule,depth+1,false,out.ns,false);
                }
                info.list=list(CSSRuleList,()=>info.rules);
                if(type===4)info.media=new MediaList(token,()=>P.trim(P.cut(info.head,6)),v=>{replaceHead(rule,info,"@media "+cap(v));});
            }
            push(out,rule);
        }
        return out;
    }
    // A namespace can change only while there are no dependent rules.
    // Rebuild the table from the small header in sheet order so deleting
    // a redeclaration restores the earlier binding.
    function editableNamespaces(rules){
        for(let j=0;j<rules.length;j++){
            const k=state(rules[j]).kind;
            if(k!==CSSImportRule && k!==CSSNamespaceRule)fail("InvalidStateError");
        }
    }
    function rebind(rules){
        const headers=array();
        for(let j=0;j<rules.length;j++){
            const s=state(rules[j]);
            if(s.type===10)push(headers,serialize(s));
        }
        const parsed=split(joinTexts(null,0,null,headers)[1],true);
        for(let i=3;i<parsed[0].length;i+=4)if(!parsed[0][i])fail("QuotaExceededError");
        rules.ns=parsed[1];
    }
    function insert(s,parent,css,index){
        const source=cap(str(css)),i=index>>>0;
        // Conversion can remove the group or replace the sheet.
        if(parent)s=state(parent).sheet;
        const rules=parent?rulesArray(state(parent)):refresh(s);
        if(i>rules.length)fail("IndexSizeError");
        if(parent && state(parent).type===6 && rules.length>=64)fail("QuotaExceededError");
        if(rules.length>=32768)fail("QuotaExceededError");
        const entries=parent&&acceptsNested(state(parent))?
            parseNestedInsert(source,s,parent,state(parent).depth+1,state(parent).ns):
            parent?parse(source,s,parent,state(parent).depth+1,true,state(parent).ns):
            parse(source,s,null,0,true);
        if(entries.length!==1)fail("SyntaxError");
        const kind=state(entries[0]).kind;
        if(kind===CSSImportRule){
            for(let j=0;j<i;j++){
                const k=state(rules[j]).kind;
                if(k!==CSSImportRule&&k!==CSSLayerStatementRule)fail("HierarchyRequestError");
            }
        }else if(i<rules.length&&state(rules[i]).kind===CSSImportRule&&
            (kind!==CSSLayerStatementRule||(i>0&&state(rules[i-1]).kind===CSSImportRule)))fail("HierarchyRequestError");
        if(kind===CSSNamespaceRule)editableNamespaces(rules);
        else if(kind!==CSSImportRule && i<rules.length && state(rules[i]).type===10)fail("HierarchyRequestError");
        const previous=rules.ns;
        insertAt(rules,i,entries[0]);
        const undo=()=>{removeAt(rules,i);rules.ns=previous;};
        if(parent)edit(parent,undo);
        else try{
            if(kind===CSSNamespaceRule)rebind(rules);
            change(s,i,0,entries[0]);
        }catch(e){undo();throw e;}
        return i;
    }
    function remove(s,parent,index){
        const i=index>>>0;
        if(parent)s=state(parent).sheet;
        const rules=parent?rulesArray(state(parent)):refresh(s);
        if(i>=rules.length)fail("IndexSizeError");
        const ns=state(rules[i]).type===10,previous=rules.ns;
        if(ns)editableNamespaces(rules);
        const r=removeAt(rules,i);
        const undo=()=>{insertAt(rules,i,r);rules.ns=previous;};
        if(parent)edit(parent,undo);
        else try{
            if(ns)rebind(rules);
            change(s,i,1,null);
        }catch(e){undo();throw e;}
        detach(r,detachedContext(s),true);
    }
    function replaceRules(sheet,args){
        const s=sheetState(sheet);
        if(!args.length)throw new Invalid("Expected stylesheet text");
        const source=str(args[0]);
        if(!s.constructed)fail("NotAllowedError");
        // Conversion may have changed the sheet. Use that list both for
        // rollback and for disconnecting rules after a successful write.
        const old=s.rules;
        s.rules=parse(source,s,null,0,false);
        try{change(s);}catch(e){s.rules=old;throw e;}
        detachList(s,old);
    }
    class StyleSheet {
        constructor(t){if(t!==token)throw new Invalid("Illegal constructor");}
        get ownerNode(){const s=sheetState(this);return s.stamp===null||current(s)?s.owner:null;}
        get type(){sheetState(this);return "text/css";}
        get parentStyleSheet(){sheetState(this);return null;}
        get href(){const s=sheetState(this);if(!s.external)return s.moduleURL??null;
            const raw=s.owner.getAttribute("href")??"";
            try{return new URL(raw,document.URL).href;}catch{return raw;}}
        get title(){return this.ownerNode?.getAttribute("title")||null;}
        get media(){return sheetState(this).media;}
        set media(value){setMedia(sheetState(this).media,value);}
        get disabled(){const s=sheetState(this);return s.owner?s.owner.hasAttribute("disabled"):s.disabled;}
        set disabled(v){
            const s=sheetState(this);
            if(s.owner)s.owner.toggleAttribute("disabled",!!v);
            else {const old=s.disabled;s.disabled=!!v;try{change(s);}catch(e){s.disabled=old;throw e;}}
        }
    }
    class CSSStyleSheet extends StyleSheet {
        constructor(options=undefined,owner=null,external=false){
            super(token);
            const constructed=options!==token;
            if(constructed){owner=null;external=false;}
            const doc=owner?.ownerDocument??document;
            const s={__proto__:null,sheet:this,doc,constructed,owner,external,last:null,rules:array(),
                     stamp:null,mark:null,css:"",texts:null,
                     disabled:constructed && !!options?.disabled,
                     mediaText:constructed?mediaList(cap(str(options?.media??"")))[0]:""};
            set(sheetsByObject,this,s);
            s.list=list(CSSRuleList,()=>refresh(s));
            s.media=new MediaList(token,()=>owner?owner.getAttribute("media")??"":s.mediaText,v=>{
                if(owner)owner.setAttribute("media",v);
                else {const old=s.mediaText;s.mediaText=cap(v);try{change(s);}catch(e){s.mediaText=old;throw e;}}
            });
        }
        get cssRules(){const s=sheetState(this);refresh(s);return s.list;}
        get rules(){const s=sheetState(this);refresh(s);return s.list;}
        insertRule(rule,index=0){return insert(sheetState(this),null,rule,index);}
        deleteRule(index){remove(sheetState(this),null,index);}
        get ownerRule(){sheetState(this);return null;}
        // CSSOM §6.1.2.2: what Internet Explorer had.
        addRule(selector="undefined",block="undefined",index=undefined){
            const s=sheetState(this),text=str(selector)+" { "+str(block)+" }";
            insert(s,null,text,index===undefined?refresh(s).length:index);
            return -1;
        }
        removeRule(index=0){remove(sheetState(this),null,index);}
        replaceSync(source){replaceRules(this,arguments);}
        async replace(source){replaceRules(this,arguments);return this;}
    }
    const exposed=[CSSGroupingRule,CSSConditionRule,CSSSupportsRule,CSSLayerBlockRule,CSSLayerStatementRule,CSSContainerRule,CSSPageRule,CSSMarginRule,CSSPropertyRule,CSSStartingStyleRule,CSSScopeRule,CSSNestedDeclarations,
                    CSSRule,CSSRuleList,StyleSheetList,StyleSheet,CSSStyleSheet,CSSStyleRule,CSSMediaRule,
                    CSSImportRule,CSSNamespaceRule,CSSCounterStyleRule,CSSFontFeatureValuesRule,CSSFontFaceRule,CSSKeyframesRule,CSSKeyframeRule,MediaList];
    for(let i=0;i<exposed.length;i++)expose(exposed[i].name,exposed[i]);
    // Web IDL CSSOMString conversion: Symbols are a TypeError, not "Symbol(...)".
    function cssString(v,label){
        if(typeof v==="symbol")throw new Invalid("Failed to convert property descriptor "+label+" to a string");
        return cap(str(v));
    }
    // CSS Properties and Values API 1 §4: the members are read and converted in IDL order,
    // `name` and `inherits` are required, and the validation itself is the stylesheet parser's.
    share(P.css,"registerProperty",{__proto__:null,configurable:true,writable:true,value:function registerProperty(definition){
        if(definition===null||definition===undefined)
            throw new Invalid("Failed to execute 'registerProperty' on 'CSS': a property descriptor is required");
        const name=definition.name;
        if(name===undefined)throw new Invalid("'name' is a required member of the property descriptor");
        const n=cssString(name,"name");
        const syntax=definition.syntax;
        const s=syntax===undefined?"*":cssString(syntax,"syntax");
        const inherits=definition.inherits;
        if(inherits===undefined)throw new Invalid("'inherits' is a required member of the property descriptor");
        const b=!!inherits;
        const initialValue=definition.initialValue;
        const v=initialValue===undefined?undefined:cssString(initialValue,"initialValue");
        registerPropertyHook(n,s,b,v);
    }});
    const kinds=["STYLE_RULE",1,"IMPORT_RULE",3,"MEDIA_RULE",4,"FONT_FACE_RULE",5,"KEYFRAMES_RULE",7,"KEYFRAME_RULE",8,"PAGE_RULE",6,"NAMESPACE_RULE",10,"SUPPORTS_RULE",12,"MARGIN_RULE",9,"COUNTER_STYLE_RULE",11,"FONT_FEATURE_VALUES_RULE",14];
    for(let i=0;i<kinds.length;i+=2){
        const d={__proto__:null,value:kinds[i+1],enumerable:true};
        define(CSSRule,kinds[i],d);
        define(CSSRule.prototype,kinds[i],d);
    }
    function linked(node){
        const kind=ownerKind(node);
        if(!kind)return null;
        const stamp=kind===1?styleStamp(node):null,known=get(links,node);
        if(!known||sheetState(known).stamp!==stamp){
            const sheet=new CSSStyleSheet(token,node,kind===2);
            sheetState(sheet).stamp=stamp;
            set(links,node,sheet);
        }
        if(!get(retained,node))hold(node);
        return get(links,node);
    }
    // Element wrappers are weak (dom.rs, "Identity"): a style or link element the page no longer
    // references would get a new wrapper after a collection, and with it a new sheet, so the
    // sheet's rule objects and their styles would be lost. `held` keeps the wrapper of each
    // connected owner with a sheet alive; owners that left the document are dropped from it once
    // it has doubled since the last sweep.
    const held=array(),retained=new P.WeakMap();
    let sweepAt=16;
    function hold(node){
        if(held.length>=sweepAt){
            let n=0;
            for(let i=0;i<held.length;i++){
                const v=held[i];
                if(ownerKind(v))held[n++]=v;
                else set(retained,v,false);
            }
            held.length=n;
            sweepAt=n*2>16?n*2:16;
        }
        set(retained,node,true);
        push(held,node);
    }
    const owners=[P.HTMLStyleElementPrototype,P.HTMLLinkElementPrototype];
    for(let i=0;i<2;i++){
        const p=owners[i];
        prop(p,"sheet",function(){return linked(this);});
        prop(p,"disabled",function(){return this.hasAttribute("disabled");},
            function(v){this.toggleAttribute("disabled",!!v);});
    }
    const scopes=[P.DocumentPrototype,P.ShadowRootPrototype];
    for(let i=0;i<2;i++)prop(scopes[i],"styleSheets",function(){
        const doc=this;
        if(!get(lists,doc))set(lists,doc,list(StyleSheetList,()=>{
            const nodes=doc.querySelectorAll("style,link"),out=array();
            for(let i=0;i<nodes.length;i++){const sheet=linked(nodes[i]);if(sheet)push(out,sheet);}
            return out;
        }));
        return get(lists,doc);
    });
    // `document.adoptedStyleSheets`: an observable array (WebIDL). The proxy target is the list
    // itself, a dense array that only these traps change, by defining or deleting own properties
    // after the checks and the sync to the document have passed. A list replaced by a later
    // assignment keeps its checks but no longer syncs.
    const slot=value=>({__proto__:null,value,writable:true,enumerable:true,configurable:true});
    function observe(doc,list,shadow){
        const a={__proto__:null,list,proxy:null};
        // `sheets` (an internal array) becomes the content of the list.
        function commit(sheets){
            if(get(adopted,doc)===a)install(doc,shadow,sheets);
            else for(let i=0;i<sheets.length;i++)if(!sheetState(sheets[i]).constructed)fail("NotAllowedError");
        }
        function put(i,v){
            if(i>list.length)return false;
            if(i>=64)fail("QuotaExceededError");
            const next=array();
            for(let j=0;j<list.length;j++)next[j]=list[j];
            next[i]=v;
            commit(next);
            return rdef(list,i,slot(v));
        }
        function resize(v){
            const n=v>>>0;
            if(n!==+v)throw new P.RangeError("Invalid array length");
            if(n>list.length)return false;
            if(n<list.length){
                const next=array();
                for(let j=0;j<n;j++)next[j]=list[j];
                commit(next);
                list.length=n;
            }
            return true;
        }
        a.proxy=new ProxyCtor(list,{__proto__:null,
            set(t,k,v,r){
                if(isIndex(k))return put(k>>>0,v);
                if(k==="length")return resize(v);
                return rset(t,k,v,r);
            },
            defineProperty(t,k,d){
                setProto(d,null); // A fresh copy made by the engine: read only what the caller gave.
                if(!isIndex(k) && k!=="length")return rdef(t,k,d);
                if(own(d,"get")||own(d,"set"))return false;
                if(k==="length"){
                    if(d.configurable===true||d.enumerable===true||d.writable===false)return false;
                    return own(d,"value")?resize(d.value):true;
                }
                if(d.configurable===false||d.enumerable===false||d.writable===false)return false;
                return own(d,"value")?put(k>>>0,d.value):true;
            },
            deleteProperty(t,k){
                if(k==="length")return false;
                if(!isIndex(k))return rdel(t,k);
                return (k>>>0)+1===list.length && resize(k>>>0);
            },
            preventExtensions(){return false;}
        });
        set(adopted,doc,a);
        return a;
    }
    function assign(doc,values,shadow){
        const list=[];
        for(const v of values){if(list.length>=64)fail("QuotaExceededError");rdef(list,list.length,slot(v));}
        install(doc,shadow,list);
        observe(doc,list,shadow);
    }
    for(let i=0;i<2;i++){
        const shadow=i===1;
        prop(scopes[i],"adoptedStyleSheets",function(){
            const a=get(adopted,this);
            if(a)return a.proxy;
            install(this,shadow,array()); // Checks the receiver.
            return observe(this,[],shadow).proxy;
        },function(v){assign(this,v,shadow);});
    }
    // Keep the original constructor and parser private even when the page
    // replaces the global constructor or its public replaceSync method.
    return (css,url)=>{
        const sheet=new CSSStyleSheet({__proto__:null}),s=sheetState(sheet);
        s.moduleURL=url;
        s.rules=parse(css,s,null,0,false);
        return sheet;
    };
})
