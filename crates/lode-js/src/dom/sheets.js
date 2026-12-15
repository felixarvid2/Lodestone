// External response bytes reach this module only through linkText, which
// returns the text of a <link> sheet when the core attests that its final
// (post-redirect) result is origin-clean, and null otherwise (SecurityError).
// A mutation of a clean link sheet hands the new text to the core (setLinkText),
// which checks the sheet is still clean and applies it at the next rendering update.
// Installed lazily (lazy.rs): until the function returns, read built-ins only
// from the primordials record `P`, define on shared objects only through
// `share`, use descriptors without prototype and index own elements instead
// of iterating.
(function (P, share, split, adopt, linkText, setLinkText, pageParts) {
    "use strict";
    const states=new P.WeakMap(), links=new P.WeakMap(), lists=new P.WeakMap(), adopted=new P.WeakMap();
    const get=P.weakMapGet, set=P.weakMapSet;
    const define=P.defineProperty, from=P.arrayFrom, str=P.String;
    const Exception=P.DOMException, Invalid=P.TypeError, ProxyCtor=P.Proxy, token={};
    const fail=name=>{throw new Exception(name,name);};
    const state=o=>{const s=get(states,o);if(!s)throw new Invalid("Illegal invocation");return s;};
    const prop=(o,k,get,set)=>share(o,k,{__proto__:null,get,set,enumerable:true,configurable:true});
    const expose=(k,value)=>share(P.global,k,{__proto__:null,value,writable:true,configurable:true});
    const text=items=>items.map(r=>r.cssText).join("\n");
    const cap=s=>{if(s.length>262144)fail("QuotaExceededError");return s;};
    class CSSRuleList {
        constructor(t){if(t!==token)throw new Invalid("Illegal constructor");}
        get length(){return state(this).items().length;}
        item(i){return state(this).items()[i>>>0]??null;}
        [P.iterator](){return state(this).items()[Symbol.iterator]();}
    }
    class StyleSheetList extends CSSRuleList {}
    function list(Class,items){
        const target=new Class(token);
        const obj=new ProxyCtor(target,{__proto__:null,get(t,k,r){
            if(typeof k==="string" && str(k>>>0)===k)return items()[k>>>0];
            return Reflect.get(t,k,r);
        }});
        set(states,obj,{items});return obj;
    }
    class MediaList {
        constructor(t,read,write){if(t!==token)throw new Invalid("Illegal constructor");set(states,this,{read,write});}
        get mediaText(){return state(this).read();}
        set mediaText(v){state(this).write(str(v));}
        get length(){return this.mediaText?this.mediaText.split(",").length:0;}
        item(i){return this.mediaText.split(",")[i>>>0]?.trim()||null;}
        toString(){return this.mediaText;}
    }
    function sync(doc,array){
        if(array.length>64)fail("QuotaExceededError");
        const values=[];
        for(const sheet of array){
            const s=state(sheet);
            if(!s.constructed || s.doc!==doc)fail("NotAllowedError");
            if(s.disabled)continue;
            const css=text(s.rules);
            values.push(cap(s.mediaText?"@media "+s.mediaText+" { "+css+" }":css));
        }
        adopt(doc,values);
    }
    function change(s){
        if(s.constructed){
            cap(text(s.rules));
            const arr=get(adopted,s.doc);
            if(arr && arr.includes(s.sheet))sync(s.doc,arr);
        }else{
            if(s.external){
                // The core rechecks: the link may have changed to a sheet that is not clean.
                const css=cap(text(s.rules));
                if(!setLinkText(s.owner,css))fail("SecurityError");
                s.last=css;
                return;
            }
            const css=cap(text(s.rules));
            s.owner.textContent=css;
            s.last=css;
        }
    }
    function refresh(s){
        if(s.external){
            const css=linkText(s.owner);
            if(css===null)fail("SecurityError");
            if(s.last!==css){
                cap(css);
                try{s.rules=parse(css,s,null,0,false);}
                catch(e){if(e.name!=="SyntaxError")throw e;s.rules=[];}
                s.last=css;
            }
            return s.rules;
        }
        if(!s.constructed && s.last!==s.owner.textContent){
            const css=cap(s.owner.textContent);
            try{s.rules=parse(css,s,null,0,false);}
            catch(e){if(e.name!=="SyntaxError")throw e;s.rules=[];}
            s.last=css;
        }
        return s.rules;
    }
    class CSSRule {
        constructor(t,s){if(t!==token)throw new Invalid("Illegal constructor");set(states,this,s);}
        get parentStyleSheet(){return state(this).sheet.sheet;}
        get parentRule(){return state(this).parent;}
        get type(){return state(this).type;}
        get cssText(){
            const s=state(this);
            if(s.body===null)return s.head+";";
            const body=s.type===6?(s.style?s.style.cssText:s.body)+" "+text(s.rules):
                s.rules?text(s.rules):s.style?s.style.cssText:s.body;
            return s.head+" { "+body+" }";
        }
    }
    function declaration(rule){
        const s=state(rule);
        if(s.style)return s.style;
        // Reuse the engine's CSSStyleDeclaration parser and property mapping.
        const holder=s.sheet.doc.createElement("span"), style=holder.style;
        style.cssText=s.body;
        function write(fn){
            const old=style.cssText;
            const result=fn();
            try{change(s.sheet);}catch(e){style.cssText=old;throw e;}
            return result;
        }
        s.style=new ProxyCtor(style,{__proto__:null,
            get(t,k){
                if(k==="parentRule")return rule;
                const v=t[k];
                if(typeof v!=="function")return v;
                if(k==="setProperty"||k==="removeProperty")return (...args)=>write(()=>v.apply(t,args));
                return v.bind(t);
            },
            set(t,k,v){write(()=>{t[k]=v;});return true;}
        });
        return s.style;
    }
    class CSSStyleRule extends CSSRule {
        get selectorText(){return state(this).head;}
        set selectorText(v){
            const s=state(this), parts=split(cap(str(v)+" {}"));
            if(parts.length!==4 || parts[0] || !parts[3])return;
            const old=s.head;s.head=parts[1];
            try{change(s.sheet);}catch(e){s.head=old;throw e;}
        }
        get style(){return declaration(this);}
    }
    class CSSImportRule extends CSSRule {
        get href(){return state(this).head.match(/(?:url\(\s*)?["']?([^"'\s)]+)["']?\)?/g)?.[1]?.replace(/^url\(|\)$|["']/g,"")??"";}
        get styleSheet(){return null;}
    }
    class CSSFontFaceRule extends CSSRule {
        get style(){
            const s=state(this),body=s.body;
            if(!s.descriptors)s.descriptors=Object.freeze({
                cssText:body,getPropertyValue(k){
                    for(const decl of body.split(";")){
                        const i=decl.indexOf(":");
                        if(i>=0 && decl.slice(0,i).trim().toLowerCase()===str(k).toLowerCase())return decl.slice(i+1).trim();
                    }
                    return "";
                },setProperty(){fail("NoModificationAllowedError");},removeProperty(){fail("NoModificationAllowedError");}
            });
            return s.descriptors;
        }
    }
    class CSSKeyframesRule extends CSSRule {
        get name(){return state(this).head.slice(10).trim();}
        get cssRules(){return state(this).list;}
    }
    class CSSGroupingRule extends CSSRule {
        get cssRules(){return state(this).list;}
        insertRule(rule,i=0){return insert(state(this).sheet,this,rule,i);}
        deleteRule(i){remove(state(this).sheet,this,i);}
    }
    class CSSMediaRule extends CSSGroupingRule{
        get conditionText(){return state(this).head.slice(6).trim()}
        get media(){return state(this).media}
    }
    class CSSSupportsRule extends CSSGroupingRule{
        get conditionText(){return state(this).head.slice(9).trim()}
    }
    class CSSLayerBlockRule extends CSSGroupingRule{
        get name(){return state(this).head.slice(6).trim()}
    }
    class CSSLayerStatementRule extends CSSRule{
        get nameList(){return P.freeze(state(this).head.slice(6).split(",").map(x=>x.trim()))}
    }
    class CSSContainerRule extends CSSGroupingRule{
        get conditionText(){return state(this).head.slice(10).trim()}
        get containerName(){return /^(?!not\s)([^\s(]+)\s+/i.exec(this.conditionText)?.[1]??""}
        get containerQuery(){return this.conditionText.slice(this.containerName.length).trim()}
    }
    class CSSPageRule extends CSSGroupingRule{
        get selectorText(){return state(this).head.slice(5).trim()}
        set selectorText(v){
            v=cap(str(v)).trim();
            if(/[{};@]/.test(v))return;
            const s=state(this),old=s.head;s.head="@page "+v;
            try{change(s.sheet)}catch(e){s.head=old;throw e}
        }
        get style(){return declaration(this)}
    }
    const classes=new P.Map();
    P.mapSet(classes,"supports",[CSSSupportsRule,12]);P.mapSet(classes,"container",[CSSContainerRule,0]);
    P.mapSet(classes,"layer",[CSSLayerBlockRule,0]);P.mapSet(classes,"page",[CSSPageRule,6]);
    P.mapSet(classes,"",[CSSStyleRule,1]);P.mapSet(classes,"media",[CSSMediaRule,4]);
    P.mapSet(classes,"import",[CSSImportRule,3]);P.mapSet(classes,"font-face",[CSSFontFaceRule,5]);
    P.mapSet(classes,"keyframes",[CSSKeyframesRule,7]);
    function parse(css,s,parent,depth,strict){
        if(depth>16)fail("QuotaExceededError");
        const parts=split(cap(css)),out=[];
        for(let i=0;i<parts.length;i+=4){
            const name=parts[i],head=parts[i+1],body=parts[i+2];
            const keyframe=parent instanceof CSSKeyframesRule;
            if(!keyframe && (!parts[i+3] || !head)){
                if(strict)fail("SyntaxError");
                continue;
            }
            if(name==="import" && (s.constructed||parent)){
                if(strict)fail("SyntaxError");
                continue;
            }
            const spec=keyframe?[CSSRule,8]:name==="layer"&&body===null?
                [CSSLayerStatementRule,0]:P.mapGet(classes,name)??[CSSRule,0];
            const Class=spec[0],type=spec[1];
            const info={__proto__:null,sheet:s,parent,type,head,body,depth};
            const rule=new Class(token,info);
            if(rule instanceof CSSGroupingRule||type===7){
                if(body===null)fail("SyntaxError");
                const page=type===6?pageParts(body):null;
                if(page)info.body=page[0];
                info.rules=parse(page?page[1]:body,s,rule,depth+1,strict);
                info.list=list(CSSRuleList,()=>info.rules);
                if(type===4)info.media=new MediaList(token,()=>rule.conditionText,v=>{info.head="@media "+cap(v);change(s);});
            }
            out.push(rule);
        }
        return out;
    }
    function insert(s,parent,css,index){
        const source=cap(str(css)),i=index>>>0;
        const rules=parent?state(parent).rules:refresh(s);
        if(i>rules.length)fail("IndexSizeError");
        if(rules.length>=1024)fail("QuotaExceededError");
        const entries=parse(source,s,parent,parent?state(parent).depth+1:0,true);
        if(entries.length!==1)fail("SyntaxError");
        if(entries[0].type===3 && rules.slice(0,i).some(r=>r.type!==3))fail("HierarchyRequestError");
        rules.splice(i,0,entries[0]);
        try{change(s);}catch(e){rules.splice(i,1);throw e;}
        return i;
    }
    function remove(s,parent,index){
        const rules=parent?state(parent).rules:refresh(s),i=index>>>0;
        if(i>=rules.length)fail("IndexSizeError");
        const [r]=rules.splice(i,1);
        try{change(s);}catch(e){rules.splice(i,0,r);throw e;}
    }
    class CSSStyleSheet {
        constructor(options={},owner=null,external=false){
            const constructed=options!==token;
            if(constructed){owner=null;external=false;}
            const doc=owner?.ownerDocument??document;
            const s={sheet:this,doc,constructed,owner,external,last:null,rules:[],disabled:!!options?.disabled,
                     mediaText:str(options?.media??"")};
            set(states,this,s);
            s.list=list(CSSRuleList,()=>refresh(s));
            s.media=new MediaList(token,()=>owner?owner.getAttribute("media")??"":s.mediaText,v=>{
                if(owner)owner.setAttribute("media",v);
                else {s.mediaText=cap(v);change(s);}
            });
        }
        get cssRules(){const s=state(this);refresh(s);return s.list;}
        get ownerNode(){return state(this).owner;}
        get type(){return "text/css";}
        get href(){const s=state(this);if(!s.external)return null;
            const raw=s.owner.getAttribute("href")??"";
            try{return new URL(raw,document.URL).href;}catch{return raw;}}
        get title(){return this.ownerNode?.getAttribute("title")||null;}
        get media(){return state(this).media;}
        get disabled(){const s=state(this);return s.owner?s.owner.hasAttribute("disabled"):s.disabled;}
        set disabled(v){
            const s=state(this);
            if(s.owner)s.owner.toggleAttribute("disabled",!!v);
            else {s.disabled=!!v;change(s);}
        }
        insertRule(rule,index=0){return insert(state(this),null,rule,index);}
        deleteRule(index){remove(state(this),null,index);}
        replaceSync(source){
            const s=state(this);
            if(!s.constructed)fail("NotAllowedError");
            const old=s.rules;
            s.rules=parse(str(source),s,null,0,false);
            try{change(s);}catch(e){s.rules=old;throw e;}
        }
    }
    const exposed=[CSSGroupingRule,CSSSupportsRule,CSSLayerBlockRule,CSSLayerStatementRule,CSSContainerRule,CSSPageRule,
                    CSSRule,CSSRuleList,StyleSheetList,CSSStyleSheet,CSSStyleRule,CSSMediaRule,
                    CSSImportRule,CSSFontFaceRule,CSSKeyframesRule,MediaList];
    for(let i=0;i<exposed.length;i++)expose(exposed[i].name,exposed[i]);
    const kinds=["STYLE_RULE",1,"IMPORT_RULE",3,"MEDIA_RULE",4,"FONT_FACE_RULE",5,"KEYFRAMES_RULE",7,"PAGE_RULE",6,"SUPPORTS_RULE",12];
    for(let i=0;i<kinds.length;i+=2)
        define(CSSRule,kinds[i],{__proto__:null,value:kinds[i+1],enumerable:true});
    function linked(node){
        const external=node instanceof HTMLLinkElement;
        if(!node.isConnected || (external && !/(^|\s)stylesheet(\s|$)/i.test(node.rel)))return null;
        if(!get(links,node))set(links,node,new CSSStyleSheet(token,node,external));
        return get(links,node);
    }
    const owners=[P.HTMLStyleElementPrototype,P.HTMLLinkElementPrototype];
    for(let i=0;i<2;i++){
        const p=owners[i];
        prop(p,"sheet",function(){return linked(this);});
        prop(p,"disabled",function(){return this.hasAttribute("disabled");},
            function(v){this.toggleAttribute("disabled",!!v);});
    }
    prop(P.DocumentPrototype,"styleSheets",function(){
        if(!get(lists,this))set(lists,this,list(StyleSheetList,()=>
            from(this.querySelectorAll("style,link")).map(linked).filter(Boolean)));
        return get(lists,this);
    });
    function assign(doc,values){
        const arr=[];
        for(const v of values){if(arr.length>=64)fail("QuotaExceededError");arr.push(v);}
        sync(doc,arr);
        const proxy=new ProxyCtor(arr,{__proto__:null,set(t,k,v){
            const next=t.slice();
            if(k==="length" && v>64 || typeof k==="string" && str(k>>>0)===k && (k>>>0)>=64)fail("QuotaExceededError");
            next[k]=v;
            if(get(adopted,doc)===proxy)sync(doc,next);
            t[k]=v;return true;
        }});
        set(adopted,doc,proxy);
    }
    prop(P.DocumentPrototype,"adoptedStyleSheets",function(){
        if(!get(adopted,this))assign(this,[]);
        return get(adopted,this);
    },function(v){assign(this,v);});
})
