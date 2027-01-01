// Private records never reach page code. Style updates are separate from the
// DOM attributes; the document clock and the native cascade sample the effect.
(function(P,share,clock,send,list,valid,ease,percent){
    "use strict";
    const get=P.weakMapGet, set=P.weakMapSet, state=new P.WeakMap(), effects=new P.WeakMap();
    const origins=new P.WeakMap(), scrolls=new P.WeakMap(), str=P.String, page=P.page;
    const array=()=>P.setPrototypeOf([],null), live=array();
    // Number of values per animation row built by `list` in motion.rs.
    const ROW=18, ops=["replace","add","accumulate"];
    const invalid=()=>{throw new P.TypeError("Invalid animation input")};
    const fail=k=>{throw new P.DOMException(k,k)};
    const quota=()=>fail("QuotaExceededError");
    const read=(map,k)=>get(map,k)||invalid(), anim=a=>read(state,a), effect=e=>read(effects,e);
    const rec=()=>({__proto__:null});
    function prop(o,k,value){
        P.defineProperty(o,k,{__proto__:null,value,enumerable:true,writable:true,configurable:true});
    }
    function method(o,k,value){
        share(o,k,{__proto__:null,value,writable:true,enumerable:true,configurable:true});
    }
    function finite(v){
        const n=+v;
        return P.isFinite(n)?n:invalid();
    }
    function bounded(v){
        const n=finite(v);
        return P.abs(n)<=1e10?n:quota();
    }
    function timing(input,old){
        if(typeof input==="number")input={__proto__:null,duration:input};
        const t={__proto__:null,delay:0,endDelay:0,iterationStart:0,iterations:1,duration:"auto",easing:"linear",direction:"normal",fill:"auto"};
        const keys=P.keys(t);
        for(let i=0;i<keys.length;i++){
            const k=keys[i],v=input==null?undefined:input[k];
            if(v===undefined){if(old)t[k]=old[k];continue;}
            if(k==="duration"&&v==="auto")continue;
            if(k==="iterations"&&+v===Infinity)t[k]=Infinity;
            else if(k==="direction"||k==="fill"||k==="easing")t[k]=str(v);
            else t[k]=bounded(v);
        }
        if(t.duration<0||t.iterations<0||t.iterationStart<0||
           !P.regexpExec(/^(normal|reverse|alternate|alternate-reverse)$/,t.direction)||
           !P.regexpExec(/^(none|auto|both|forwards|backwards)$/,t.fill)||
           t.easing.length>65536||ease(t.easing,0)===null)invalid();
        return t;
    }
    function duration(t){return t.duration==="auto"?0:t.duration;}
    function active(t){return duration(t)===0?0:duration(t)*t.iterations;}
    function end(t){const n=t.delay+active(t)+t.endDelay;return n>0?n:0;}
    function copy(o){
        const result={},keys=P.keys(o);
        for(let i=0;i<keys.length;i++)prop(result,keys[i],o[keys[i]]);
        return result;
    }
    function css(k){
        if(P.cut(k,0,2)==="--")return k;
        if(k==="cssFloat")return "float";
        if(k==="cssOffset")return "offset";
        let s="";
        for(let i=0;i<k.length;i++)s+=k[i]>="A"&&k[i]<="Z"?"-"+P.lower(k[i]):k[i];
        return s;
    }
    function frame(){
        return {__proto__:null,offset:null,computedOffset:0,easing:"linear",composite:"auto"};
    }
    function operation(v){
        if(v==="replace"||v==="add"||v==="accumulate")return v;
        invalid();
    }
    const code=v=>v==="add"?1:v==="accumulate"?2:0;
    function item(f,k,v,budget){
        if(k==="offset")f.offset=v==null?null:finite(v);
        else if(k==="easing"){
            f.easing=str(v);
            if(f.easing.length>65536||ease(f.easing,0)===null)invalid();
        }else if(k==="composite"){
            f.composite=v==="auto"?v:operation(str(v));
        }else if(k!=="computedOffset"&&k.length<=1024){
            const value=str(v);
            budget.left-=k.length+value.length;
            if(budget.left<0)quota();
            if(valid(css(k),value))f[k]=value;
        }
    }
    function normalize(input){
        const frames=array(),blocks=array(),budget={__proto__:null,left:65536};
        if(P.isArray(input)){
            if(input.length>128)quota();
            for(let i=0;i<input.length;i++){
                if(i>=128)quota();
                const o=input[i],f=frame();
                if(o!=null){
                    const keys=P.keys(o);
                    if(keys.length>256)quota();
                    for(let j=0;j<keys.length;j++)item(f,keys[j],o[keys[j]],budget);
                }
                frames[i]=f;
            }
        }else if(input!=null){
            const keys=P.keys(input),lookup=rec();
            if(keys.length>256)quota();
            for(let i=0;i<keys.length;i++){
                const k=keys[i];
                if(k==="offset"||k==="easing"||k==="composite")continue;
                const x=input[k],values=P.isArray(x)?x:[x];
                if(values.length>128)quota();
                for(let j=0;j<values.length;j++){
                    if(j>=128)quota();
                    const offset=values.length===1?1:j/(values.length-1);
                    if(!lookup[offset]){
                        if(frames.length>=128)quota();
                        const f=frame();f.computedOffset=offset;
                        frames[frames.length]=f;lookup[offset]=f;
                    }
                    item(lookup[offset],k,values[j],budget);
                }
            }
            P.sort(frames,(a,b)=>a.computedOffset-b.computedOffset);
            const extras=["offset","easing","composite"];
            for(let i=0;i<extras.length;i++){
                const k=extras[i],x=input[k];
                if(x==null)continue;
                const vs=P.isArray(x)?x:[x];
                if(!vs.length)continue;
                for(let j=0;j<frames.length;j++)if(k!=="offset"||j<vs.length)item(frames[j],k,vs[j%vs.length],budget);
            }
        }
        const n=frames.length;
        let last=0,start=n===1?1:0,total=0;
        for(let i=0;i<n;i++){
            const f=frames[i];
            if(f.offset!==null||i===0||i===n-1){
                const x=f.offset===null?(i===n-1?1:0):f.offset;
                if(x<0||x>1||(i>0&&x<start))invalid();
                if(P.isArray(input)||f.offset!==null){
                    for(let j=last+1;j<i;j++)frames[j].computedOffset=start+(x-start)*(j-last)/(i-last);
                    f.computedOffset=x;
                }
                last=i;start=x;
            }
            let block="animation-timing-function:"+f.easing+";";
            const keys=P.keys(f);
            for(let j=0;j<keys.length;j++){
                const k=keys[j];
                if(k!=="offset"&&k!=="computedOffset"&&k!=="easing"&&k!=="composite")block+=css(k)+":"+f[k]+";";
                if(block.length>1048576)quota();
            }
            total+=block.length;if(total>1048576)quota();
            blocks[i*2+1]=block;
        }
        for(let i=0;i<n;i++)blocks[i*2]=frames[i].computedOffset;
        return {__proto__:null,frames,blocks};
    }
    function changed(e){if(e.owner)sync(e.owner);}
    class AnimationEffect{
        constructor(){if(new.target===AnimationEffect)invalid();}
        getTiming(){return copy(effect(this).timing);}
        updateTiming(v){const e=effect(this);e.timing=timing(v,e.timing);changed(e);}
        getComputedTiming(){
            const e=effect(this),t=e.timing,r=copy(t);
            const time=e.owner?current(e.owner):null,d=duration(t),a=active(t),endTime=end(t);
            const reverse=e.owner&&e.owner.rate<0;
            const bound=x=>x<0?0:x>endTime?endTime:x;
            const first=bound(t.delay),last=bound(t.delay+a);
            const before=time<first||(time===first&&reverse),after=time>last||(time===last&&!reverse);
            const applies=time!==null&&(!before||t.fill==="backwards"||t.fill==="both")&&(!after||t.fill==="forwards"||t.fill==="both");
            let it=null,p=null;
            if(applies){
                const elapsed=bound(time)-t.delay;
                const x=t.iterationStart+(d===0?(before?0:t.iterations===Infinity?1:t.iterations):elapsed<=0?0:elapsed>=a?t.iterations:elapsed/d);
                it=P.floor(x);p=x-it;
                if((after||(!before&&elapsed>=a))&&p===0&&t.iterations>0&&elapsed>=a){it--;p=1;}
                if(t.direction==="reverse"||(t.direction==="alternate"&&it%2===1)||(t.direction==="alternate-reverse"&&it%2===0))p=1-p;
                p=ease(t.easing,p);
            }
            prop(r,"duration",d);prop(r,"fill",t.fill==="auto"?"none":t.fill);
            prop(r,"endTime",endTime);prop(r,"activeDuration",a);prop(r,"localTime",time);
            prop(r,"progress",p);prop(r,"currentIteration",it);return r;
        }
    }
    function iterationMode(v){
        const mode=str(v);
        return mode==="replace"||mode==="accumulate"?mode:invalid();
    }
    class KeyframeEffect extends AnimationEffect{
        constructor(target,frames,options){
            super();
            const old=get(effects,target);
            if(old){set(effects,this,{__proto__:null,target:old.target,keys:old.keys,timing:old.timing,owner:null,composite:old.composite,iteration:old.iteration});return;}
            if(target!==null)valid(target);
            const iteration=options?.iterationComposite;
            const composite=operation(str(options?.composite??"replace"));
            if(options&&options.pseudoElement!=null)fail("NotSupportedError");
            set(effects,this,{__proto__:null,target,keys:normalize(frames),timing:timing(options),owner:null,composite,
                iteration:iterationMode(iteration===undefined?"replace":iteration),pseudo:null});
        }
        get target(){return effect(this).target;}
        set target(v){const e=effect(this);if(v!==null)valid(v);e.target=v;changed(e);}
        get pseudoElement(){return effect(this).pseudo??null;}
        get composite(){return effect(this).composite;}
        set composite(v){const e=effect(this);e.composite=operation(str(v));changed(e);}
        get iterationComposite(){return effect(this).iteration;}
        set iterationComposite(v){const e=effect(this);e.iteration=iterationMode(v);changed(e);}
        setKeyframes(v){const e=effect(this);if(e.owner?.transition)fail("NotSupportedError");e.keys=normalize(v);e.edited=true;changed(e);}
        getKeyframes(){
            const a=effect(this).keys.frames,out=[];
            for(let i=0;i<a.length;i++)prop(out,i,copy(a[i]));
            return out;
        }
    }
    class AnimationTimeline{
        constructor(){if(new.target===AnimationTimeline)invalid();}
        get currentTime(){const origin=get(origins,this);if(origin===undefined)invalid();return clock()-origin;}
        // Web Animations 2 §4.1: a document timeline has no duration; a scroll-driven one is
        // always 100% (CSS Scroll-driven Animations 1 §2.2.2).
        get duration(){
            const origin=get(origins,this);if(origin===undefined)invalid();
            return get(scrolls,this)?percent():null;
        }
    }
    class DocumentTimeline extends AnimationTimeline{
        constructor(options){super();set(origins,this,bounded(options?.originTime??0));}
    }
    // A CSS scroll-driven animation's timeline. Its scroll progress is sampled natively, so
    // only its duration is exposed until the ScrollTimeline API lands.
    class ScrollDrivenTimeline extends AnimationTimeline{
        constructor(){super();}
    }
    function scrollTimeline(){
        const t=new ScrollDrivenTimeline();
        set(origins,t,0);set(scrolls,t,true);
        return t;
    }
    const timeline=new DocumentTimeline();
    const now=s=>s.timeline===null?null:clock()-get(origins,s.timeline);
    const blank=timing(null);
    const params=s=>s.effect?effect(s.effect).timing:blank;
    function current(s){
        if(s.start===null||s.paused||s.timeline===null)return s.hold;
        const t=(now(s)-s.start)*s.rate;
        const max=end(params(s));
        return s.rate<0?(t<0?0:t):(t>max?max:t);
    }
    // A scroll-driven animation runs on no clock here, so it never ends by itself.
    function finished(s){const t=current(s);return !s.scroll&&!s.paused&&t!==null&&(s.rate<0?t<=0:s.rate>0&&t>=end(params(s)));}
    let next=0,pending=false;
    function remember(s){
        if(s.tracked)return;
        if(live.length>=4096)quota();
        live[live.length]=s;s.tracked=true;
    }
    function drop(s){
        // The frame loop goes from the end: what it drops is near there.
        for(let i=live.length-1;i>=0;i--)if(live[i]===s){
            for(let j=i+1;j<live.length;j++)live[j-1]=live[j];
            live.length--;break;
        }
        s.tracked=false;
    }
    function wake(){
        if(!pending&&P.raf){pending=true;P.raf(tick);}
    }
    function sync(s){
        const e=s.effect?effect(s.effect):null,node=e?e.target:null,t=params(s),time=current(s);
        if(s.last&&(s.last!==node||time===null)){send(s.last,s.id);s.last=null;}
        if(time===null)return;
        if(!s.tracked&&live.length>=4096)quota();
        if(node){
            let ops="";
            for(let i=0;i<e.keys.blocks.length/2;i++){
                const v=e.keys.frames[i].composite;
                ops+=v==="auto"?"-":str(code(v));
            }
            send(node,s.id,++s.revision,s.css,s.slot,time,s.rate,s.paused||s.timeline===null,false,
                 t.delay,duration(t),t.iterations,t.iterationStart,t.direction,t.fill,t.easing,e.keys.blocks,t.endDelay,!!e.edited,s.transition,code(e.composite),ops,e.iteration==="accumulate",s.pseudo??"",s.timeline===null);
            s.last=node;
        }
        remember(s);
        if(!s.scroll&&!s.paused&&s.rate&&s.timeline)wake();
    }
    function seek(s,time){
        s.hold=time;
        s.start=time===null||s.paused||!s.rate||s.timeline===null?null:now(s)-time/s.rate;
        if(!finished(s)&&(s.done||(s.promise&&!s.resolve))){s.done=false;s.promise=null;}
        sync(s);
    }
    class AnimationPlaybackEvent extends P.Event{
        constructor(type,init){super(type,init);played(this,{__proto__:null,currentTime:init?.currentTime??null,timelineTime:init?.timelineTime??null});}
    }
    const played=P.fields(AnimationPlaybackEvent.prototype,["currentTime","timelineTime"]);
    function fire(s,type){
        const e=new AnimationPlaybackEvent(type,{__proto__:null,currentTime:current(s),timelineTime:now(s)});
        P.dispatchEvent(s.obj,e);
        const handler=s["on"+type];
        if(typeof handler==="function")P.reflectApply(handler,s.obj,[e]);
    }
    function complete(s){
        ready(s);
        if(s.done)return;
        s.done=true;
        // A non-filling author effect can be replayed from its JS handle without
        // retaining its target in the document. A CSS transition's command stays
        // until the native transition has seen its end and queued its events; the
        // next frame clears it when the native row is gone.
        const fill=params(s).fill;
        if(s.transition){
            if(s.last){s.cleanup=true;remember(s);wake();}
        }else if(s.css===null&&fill!=="both"&&fill!==(s.rate<0?"backwards":"forwards")){
            if(s.last)send(s.last,s.id);
            s.last=null;drop(s);
        }
        if(s.resolve){s.resolve(s.obj);s.resolve=null;s.reject=null;}
        if(P.queueMicrotask)P.queueMicrotask(()=>{if(s.done)fire(s,"finish");});
        else fire(s,"finish");
    }
    function tick(){
        pending=false;
        for(let i=live.length-1;i>=0;i--){
            const s=live[i];if(!s||s.scroll)continue;
            if(s.cleanup){
                if(!s.last){s.cleanup=false;drop(s);continue;}
                // The native transition dropped its row once it saw the end.
                const rows=list(s.last,true);let found=false;
                for(let k=0;k<rows.length;k+=ROW)
                    if(rows[k]===s.last&&rows[k+1]===s.css&&rows[k+2]===s.slot){found=true;break;}
                if(found){wake();continue;}
                if(s.last)send(s.last,s.id);
                s.last=null;s.cleanup=false;drop(s);
                continue;
            }
            if(s.paused||!s.rate||!s.timeline)continue;
            if(finished(s))complete(s);else wake();
        }
    }
    function ready(s){
        if(!s.waiting)return;
        s.waiting=false;
        if(s.accept){s.accept(s.obj);s.accept=null;s.refuse=null;}
    }
    function pendingTask(s){
        if(!P.queueMicrotask||s.waiting)return;
        s.waiting=true;s.ready=null;
        P.queueMicrotask(()=>ready(s));
    }
    function play(s){
        let t=current(s);
        if(s.rate<0&&(t===null||t<=0)){
            t=end(params(s));if(t===Infinity)fail("InvalidStateError");
        }else if(t===null||(s.rate>=0&&t>=end(params(s))))t=0;
        s.paused=false;seek(s,t);pendingTask(s);
    }
    function attach(s,e){
        if(e!==null){
            const v=effect(e);
            if(v.owner&&v.owner!==s){v.owner.effect=null;sync(v.owner);}
            v.owner=s;
        }
        if(s.effect&&s.effect!==e)effect(s.effect).owner=null;
        s.effect=e;sync(s);
    }
    class Animation extends P.EventTarget{
        constructor(e=null,tl=timeline){
            super();
            if(tl!==null&&get(origins,tl)===undefined)invalid();
            const s={__proto__:null,obj:this,id:++next,revision:0,css:null,transition:false,scroll:false,slot:0,effect:null,timeline:tl,last:null,
                waiting:false,accept:null,refuse:null,rate:1,paused:false,hold:null,start:null,tracked:false,done:false,promise:null,ready:null,resolve:null,reject:null,
                onfinish:null,oncancel:null,onremove:null,replaceState:"active",label:""};
            set(state,this,s);attach(s,e);
        }
        get id(){return anim(this).label;}
        set id(v){anim(this).label=P.String(v);}
        get effect(){return anim(this).effect;}
        set effect(v){attach(anim(this),v);}
        get timeline(){return anim(this).timeline;}
        set timeline(v){
            if(v!==null&&get(origins,v)===undefined)invalid();
            const s=anim(this),time=current(s);s.timeline=v;seek(s,time);
        }
        get pending(){return anim(this).waiting;}
        get playState(){
            const s=anim(this);
            styleSync(s);
            return current(s)===null?"idle":s.paused?"paused":finished(s)?"finished":"running";
        }
        get currentTime(){return current(anim(this));}
        // Web Animations 2 §2.3.11.
        get overallProgress(){
            const s=anim(this),e=s.effect?effect(s.effect):null;
            if(!e)return null;
            const time=current(s);
            if(time===null)return null;
            const endTime=end(e.timing);
            if(endTime===0)return time<0?0:1;
            if(endTime===Infinity)return 0;
            const p=time/endTime;
            return p<0?0:p>1?1:p;
        }
        set currentTime(v){
            const s=anim(this);if(v===null){if(current(s)!==null)invalid();return;}
            if(current(s)===null)s.paused=true;seek(s,bounded(v));
        }
        get startTime(){return anim(this).start;}
        set startTime(v){
            const s=anim(this);s.hold=current(s);s.start=v===null?null:bounded(v);s.paused=s.start===null;sync(s);
        }
        get playbackRate(){return anim(this).rate;}
        set playbackRate(v){const s=anim(this),time=current(s);s.rate=bounded(v);seek(s,time);}
        updatePlaybackRate(v){const s=anim(this),time=current(s);s.rate=bounded(v);seek(s,time);}
        play(){play(anim(this));}
        pause(){
            const s=anim(this),t=current(s)??(s.rate<0?end(params(s)):0);
            if(t===Infinity)fail("InvalidStateError");s.paused=true;seek(s,t);pendingTask(s);
        }
        reverse(){
            const s=anim(this);if(!s.timeline)fail("InvalidStateError");
            const t=current(s);s.rate=-s.rate;s.hold=t;s.start=null;play(s);
        }
        finish(){
            const s=anim(this),t=s.rate<0?0:end(params(s));
            if(!s.rate||t===Infinity)fail("InvalidStateError");
            s.paused=false;seek(s,t);pendingTask(s);complete(s);
        }
        cancel(){
            const s=anim(this);if(current(s)===null)return;
            if(s.last){
                if(s.css===null)send(s.last,s.id);
                else send(s.last,s.id,++s.revision,s.css,s.slot,0,1,true,true,0,0,1,0,"normal","none","linear",array(),0,false,s.transition,0,"",false,s.pseudo??"");
            }
            s.last=null;s.hold=null;s.start=null;s.paused=false;s.done=false;drop(s);
            if(s.waiting){
                if(s.refuse)s.refuse(new P.DOMException("Cancelled","AbortError"));
                s.waiting=false;s.ready=s.accept=s.refuse=null;
            }
            if(s.reject)s.reject(new P.DOMException("Cancelled","AbortError"));
            s.reject=s.resolve=s.promise=null;
            if(P.queueMicrotask)P.queueMicrotask(()=>fire(s,"cancel"));else fire(s,"cancel");
        }
        get ready(){
            const s=anim(this);
            return s.ready??(s.ready=new P.promiseCtor((resolve,reject)=>{
                if(s.waiting){s.accept=resolve;s.refuse=reject;}else resolve(this);
            }));
        }
        get finished(){
            const s=anim(this);
            if(!s.promise)s.promise=new P.promiseCtor((resolve,reject)=>{
                if(s.done||finished(s))resolve(this);else{s.resolve=resolve;s.reject=reject;}
            });
            return s.promise;
        }
        get replaceState(){return anim(this).replaceState;}
        persist(){anim(this).replaceState="persisted";}
        commitStyles(){
            const s=anim(this),e=s.effect&&effect(s.effect);
            if(!e||!e.target)fail("NoModificationAllowedError");
            const style=P.computedStyle(e.target),keys=rec(),frames=e.keys.frames;
            for(let i=0;i<frames.length;i++){
                const names=P.keys(frames[i]);
                for(let j=0;j<names.length;j++){
                    const k=names[j];
                    if(k!=="offset"&&k!=="computedOffset"&&k!=="easing"&&k!=="composite")keys[css(k)]=P.computedGet(style,css(k));
                }
            }
            const props=P.keys(keys);
            // The inline proxy supplies its own private writer. The shared
            // declaration prototype only handles read-only computed styles.
            const inline=P.styleOf(e.target);
            for(let i=0;i<props.length;i++)inline.setProperty(props[i],keys[props[i]]);
        }
    }
    class CSSAnimation extends Animation{
        constructor(){invalid();}
        get animationName(){const s=anim(this);return s.css===null||s.transition?invalid():s.css;}
    }
    class CSSTransition extends Animation{
        constructor(){invalid();}
        get transitionProperty(){const s=anim(this);return s.transition?s.css:invalid();}
    }
    // Read computed property values only. Keep the exposed dictionary separate
    // from the native keyframe input used by play, pause and seek.
    function computed(keys,points){
        const byOffset=rec(),out=array();
        for(let i=0;i<points.length;i+=4){
            const offset=points[i],name=points[i+1];
            let f=byOffset[offset];
            if(!f){
                f=frame();f.offset=f.computedOffset=offset;f.easing=points[i+3];
                byOffset[offset]=f;out[out.length]=f;
            }
            let key=name;
            if(P.cut(key,0,2)!=="--"){
                key="";
                for(let j=0;j<name.length;j++)key+=name[j]==="-"&&j+1<name.length?P.upper(name[++j]):name[j];
            }
            f[key]=points[i+2];
        }
        P.sort(out,(a,b)=>a.computedOffset-b.computedOffset);
        keys.frames=out;
    }
    const handlers=["onfinish","oncancel","onremove"];
    for(let i=0;i<handlers.length;i++){
        const key=handlers[i];
        P.defineProperty(Animation.prototype,key,{__proto__:null,configurable:true,enumerable:true,
            get(){return anim(this)[key];},set(fn){anim(this)[key]=typeof fn==="function"?fn:null;}});
    }
    // A CSS animation's play state follows its computed style: after a style change cancels
    // or pauses it, the same Animation object reports it (Web Animations 1 §5.2.3).
    function stateForRow(rows,i,quiet){
        const pseudo=rows[i+17]||"";
        let found=null;
        for(let j=0;j<live.length;j++){
            const s=live[j];
            if(s.last===rows[i]&&s.css===rows[i+1]&&s.slot===rows[i+2]&&s.transition===rows[i+12]&&(s.pseudo??"")===pseudo){found=s;break;}
        }
        if(!found){
            const e=new KeyframeEffect(rows[i],null,{__proto__:null,delay:rows[i+6],duration:rows[i+7],iterations:rows[i+8],
                direction:rows[i+9],fill:rows[i+10],easing:rows[i+11],composite:ops[rows[i+15]]});
            if(pseudo)effect(e).pseudo=pseudo;
            const a=P.setPrototypeOf(new Animation(e),rows[i+12]?CSSTransition.prototype:CSSAnimation.prototype);
            found=anim(a);found.transition=rows[i+12];found.css=rows[i+1];found.slot=rows[i+2];found.last=rows[i];
            found.pseudo=pseudo;found.hold=rows[i+3];found.rate=rows[i+4];found.paused=rows[i+5];found.scroll=rows[i+14];
            if(found.scroll)found.timeline=scrollTimeline();
            if(!found.scroll&&!found.paused&&found.rate)found.start=now(found)-found.hold/found.rate;
            remember(found);
            if(!quiet){if(!found.scroll&&!found.paused)wake();if(!found.transition)pendingTask(found);}
        }
        if(found.effect){
            const e=effect(found.effect);
            if(found.css!==null&&!found.transition){
                e.timing.delay=rows[i+6];e.timing.duration=rows[i+7];
                e.timing.iterations=rows[i+8];e.timing.direction=rows[i+9];
                e.timing.fill=rows[i+10];e.timing.easing=rows[i+11];
                found.paused=rows[i+5];found.rate=rows[i+4];
                if(found.paused){found.hold=rows[i+3];found.start=null;}
                else if(!found.scroll&&found.rate){found.hold=rows[i+3];found.start=now(found)-found.hold/found.rate;}
            }
            if(!e.edited){
                computed(e.keys,rows[i+13]);
                const own=rows[i+16],frames=e.keys.frames;
                for(let j=0;j<own.length;j+=2)for(let k=0;k<frames.length;k++)
                    if(frames[k].computedOffset===own[j])frames[k].composite=ops[own[j+1]];
            }
        }
        return found;
    }
    function styleSync(s){
        if(s.css===null||s.transition||!s.last)return;
        // Subtree, so the owner's pseudo-element rows are listed; rows of other elements are skipped.
        const rows=list(s.last,true);
        let at=-1;
        for(let i=0;i<rows.length;i+=ROW){
            if(rows[i]===s.last&&rows[i+1]===s.css&&rows[i+2]===s.slot&&(rows[i+17]||"")===(s.pseudo??"")){at=i;break;}
        }
        if(at<0){
            s.hold=null;s.start=null;s.paused=false;s.rate=1;s.done=false;drop(s);
            return;
        }
        s.paused=rows[at+5];s.rate=rows[at+4];
        if(s.paused){s.hold=rows[at+3];s.start=null;}
        else if(!s.scroll&&s.rate){s.hold=rows[at+3];s.start=now(s)-s.hold/s.rate;}
    }
    function animations(root,subtree){
        const rows=list(root,subtree),result=[];
        for(let i=0;i<rows.length;i+=ROW){
            const found=stateForRow(rows,i);
            prop(result,result.length,found.obj);
        }
        for(let i=0;i<live.length;i++){
            const s=live[i];
            if(s.css!==null||!s.last)continue;
            if(finished(s)&&params(s).fill!==(s.rate<0?"backwards":"forwards")&&params(s).fill!=="both")continue;
            if(root===s.last||(subtree&&P.containsNode(root,s.last)))prop(result,result.length,s.obj);
        }
        return result;
    }
    // The Animation object of a host transition or animation event. The row is the native
    // snapshot; an existing object for the same row is reused so getAnimations() and all
    // events of one animation see one object.
    function eventAnimation(row){return stateForRow(row,0,true).obj;}
    function isAnimation(v){
        return v!==null&&(typeof v==="object"||typeof v==="function")&&get(state,v)!==undefined;
    }
    method(P.ElementPrototype,"animate",function animate(frames,options){
        valid(this);
        const a=new Animation(new KeyframeEffect(this,frames,options),options?.timeline===undefined?timeline:options.timeline);
        a.id=str(options?.id??"");play(anim(a));return a;
    });
    method(P.ElementPrototype,"getAnimations",function getAnimations(options){valid(this);return animations(this,!!options?.subtree);});
    share(P.DocumentPrototype,"timeline",{__proto__:null,enumerable:true,configurable:true,get(){if(this!==page)invalid();return timeline;}});
    method(P.DocumentPrototype,"getAnimations",function getAnimations(){if(this!==page)invalid();return animations(this,true);});
    method(P.ShadowRootPrototype,"getAnimations",function getAnimations(){P.shadowHost(this);return animations(this,true);});
    const classes=[Animation,AnimationEffect,KeyframeEffect,AnimationTimeline,DocumentTimeline,CSSAnimation,CSSTransition,AnimationPlaybackEvent];
    for(let i=0;i<classes.length;i++)share(P.global,classes[i].name,{__proto__:null,value:classes[i],writable:true,configurable:true});
    return {__proto__:null,eventAnimation,isAnimation};
})
