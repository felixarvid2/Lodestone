// Only the native bridge can grant activation, access a host, or unmask a device.
(function(P,share,nav,host,later){
    "use strict";
    const key={__proto__:null},str=P.String,freeze=P.freeze,arr=()=>P.setPrototypeOf([],null);
    const read=P.weakMapGet,save=P.weakMapSet,controllers=new P.WeakMap(),utterances=new P.WeakMap();
    const put=(o,i,v)=>P.defineProperty(o,i,{__proto__:null,value:v,writable:true,configurable:true,enumerable:true});
    const assert=k=>{if(k!==key)throw new P.TypeError("Illegal constructor")};
    const illegal=()=>{throw new P.TypeError("Illegal invocation")};
    const clamp=x=>x<-1000?-1:x>1000?1:x/1000;
    class GamepadButton{
        constructor(k,n){
            assert(k);
            presses(this,{__proto__:null,value:clamp(n),pressed:n>=500,touched:n>0});
            freeze(this);
        }
    }
    const presses=P.fields(GamepadButton.prototype,["value","pressed","touched"]);
    let prior=arr(),actuators=arr(),reading=false;
    async function pulse(controller,type,options){
        const index=read(controllers,controller);
        if(index===undefined||type!=="dual-rumble")illegal();
        const duration=+options.duration,strong=(+options.strongMagnitude||0)*1000,weak=(+options.weakMagnitude||0)*1000;
        // Options can re-enter getGamepads. A new device may now occupy this slot.
        if(actuators[index]!==controller||!host("pulse",index,duration,strong,weak))
            throw new P.DOMException("Vibration denied","NotAllowedError");
        return "complete";
    }
    class GamepadHapticActuator{
        constructor(k,i){assert(k);save(controllers,this,i);freeze(this)}
        get type(){if(read(controllers,this)===undefined)illegal();return "dual-rumble"}
        playEffect(type,options={__proto__:null}){return pulse(this,type,options)}
        reset(){return pulse(this,"dual-rumble",{__proto__:null,duration:0})}
    }
    const eventPads=new P.WeakMap();
    class Gamepad{
        constructor(k,row,connected,actuator){
            assert(k);
            const axes=[],buttons=[];
            for(let i=0;i<row[4].length;i++)put(axes,i,clamp(row[4][i]));
            for(let i=0;i<row[5].length;i++)put(buttons,i,new GamepadButton(key,row[5][i]));
            pads(this,{__proto__:null,index:row[0],id:row[1],mapping:row[2]?"standard":"",timestamp:row[3],connected,
                axes:freeze(axes),buttons:freeze(buttons),vibrationActuator:actuator});
            freeze(this);
        }
    }
    const pads=P.fields(Gamepad.prototype,["index","id","mapping","timestamp","connected","axes","buttons","vibrationActuator"]);
    class GamepadEvent extends P.Event{
        constructor(type,init){
            super(type,init);
            const pad=init?.gamepad;
            if(!pads(pad))illegal();
            save(eventPads,this,pad);
        }
        get gamepad(){return read(eventPads,this)??illegal()}
    }
    function notifyPad(type,pad){
        const event=P.setPrototypeOf(new P.Event(type),GamepadEvent.prototype);
        save(eventPads,event,pad);
        P.sendWindow(event);
    }
    function getGamepads(){if(this!==P.navigator)illegal();return poll()}
    function poll(){
        if(reading)return freeze([]);
        reading=true;
        try{
            const data=host("pads"),rows=data?P.parse(data):arr(),current=arr(),next=arr(),out=[];
            for(let i=0;i<rows.length;i++)current[rows[i][0]]=rows[i];
            for(let i=0;i<current.length;i++){
                const row=current[i];
                if(row&&row[6]){
                    const same=prior[i]&&prior[i][1]===row[1]&&actuators[i];
                    next[i]=same||new GamepadHapticActuator(key,i);
                }
                put(out,i,row?new Gamepad(key,row,true,next[i]??null):null);
            }
            // Publish the new actuator identities before dispatching either event.
            const old=prior;
            prior=current;actuators=next;
            for(let i=0;i<4;i++){
                const prev=old[i],row=current[i];
                if(prev&&(!row||prev[1]!==row[1]))notifyPad("gamepaddisconnected",new Gamepad(key,prev,false,null));
                if(row&&(!prev||prev[1]!==row[1]))notifyPad("gamepadconnected",out[i]);
            }
            return freeze(out);
        }finally{reading=false}
    }
    function ariaNotify(message,options={__proto__:null}){host("announce",str(message),options.priority==="high")}
    class SpeechSynthesisVoice{
        constructor(k,v){
            assert(k);
            speakers(this,{__proto__:null,name:v[0],lang:v[1],voiceURI:v[2],localService:v[3],default:v[4]});
            freeze(this);
        }
    }
    const speakers=P.fields(SpeechSynthesisVoice.prototype,["name","lang","voiceURI","localService","default"]);
    function fillSpeech(event,u,index,length,time,name){
        spoken(event,{__proto__:null,utterance:u,charIndex:index,charLength:length,elapsedTime:time,name});
    }
    class SpeechSynthesisEvent extends P.Event{
        constructor(type,init){
            super(type,init);
            const index=init.charIndex>>>0,length=init.charLength>>>0,raw=init.elapsedTime;
            const elapsed=raw===undefined?0:+raw;
            if(!P.isFinite(elapsed)||elapsed>3.4028234663852886e38||elapsed< -3.4028234663852886e38)illegal();
            const value=init.name;
            if(typeof value==="symbol")illegal();
            const name=value===undefined?"":str(value),u=init.utterance;
            if(!read(utterances,u))illegal();
            fillSpeech(this,u,index,length,elapsed,name);
        }
    }
    const spoken=P.fields(SpeechSynthesisEvent.prototype,["utterance","charIndex","charLength","elapsedTime","name"]);
    class SpeechSynthesisErrorEvent extends SpeechSynthesisEvent{
        constructor(type,init){
            super(type,init);
            const code=str(init.error);
            if(!P.regexpExec(/^(canceled|interrupted|audio-busy|audio-hardware|network|synthesis-unavailable|synthesis-failed|language-unavailable|voice-unavailable|text-too-long|invalid-argument|not-allowed)$/,code))illegal();
            failures(this,{__proto__:null,error:code});
        }
    }
    const failures=P.fields(SpeechSynthesisErrorEvent.prototype,["error"]);
    class SpeechSynthesisUtterance extends P.EventTarget{
        constructor(text=""){
            super();
            const s={__proto__:null,text:str(text),lang:"",voice:null,volume:1,rate:1,pitch:1};
            for(let i=0;i<heard.length;i++)s["on"+heard[i]]=null;
            save(utterances,this,s);
        }
    }
    const heard=P.setPrototypeOf(["start","end","error","pause","resume","mark","boundary"],null);
    const uttered=o=>read(utterances,o)??illegal();
    function setting(name,convert){
        P.defineProperty(SpeechSynthesisUtterance.prototype,name,
            P.accessor(name,o=>uttered(o)[name],(o,v)=>{const s=uttered(o);s[name]=convert(v)}));
    }
    const number=v=>{v=+v;if(!P.isFinite(v))throw new P.TypeError("Expected a finite number");return v};
    const handler=v=>typeof v==="function"?v:null;
    setting("text",v=>str(v));setting("lang",v=>str(v));
    setting("voice",v=>{if(v==null)return null;if(!speakers(v))throw new P.TypeError("Expected a voice");return v});
    setting("volume",number);setting("rate",number);setting("pitch",number);
    for(let i=0;i<heard.length;i++)setting("on"+heard[i],handler);
    const queue=arr();
    let changed=null,paused=false,running=null,voices="[]",busy=false;
    function fire(item,type,error){
        const u=item.utterance,proto=error?SpeechSynthesisErrorEvent.prototype:SpeechSynthesisEvent.prototype;
        const event=P.setPrototypeOf(new P.Event(type),proto);
        fillSpeech(event,u,type==="end"?item.length:0,0,0,"");
        if(error)failures(event,{__proto__:null,error});
        P.dispatchEvent(u,event);
        try{
            const h=uttered(u)["on"+type];
            if(h)P.reflectApply(h,u,[event]);
        }catch{}
    }
    function finish(item){
        if(running!==item||paused)return;
        running=null;
        for(let i=1;i<queue.length;i++)queue[i-1]=queue[i];
        queue.length--;fire(item,"end");start();
    }
    function start(){
        if(running||paused||!queue.length)return;
        const item=queue[0];running=item;fire(item,"start");
        if(running===item&&!paused)later(()=>finish(item));
    }
    function getVoices(){
        const text=host("voices")??"[]",data=P.parse(text),out=[];
        for(let i=0;i<data.length;i++)put(out,i,new SpeechSynthesisVoice(key,data[i]));
        if(text!==voices){
            voices=text;later(()=>{
                const event=new P.Event("voiceschanged");P.dispatchEvent(synthesis,event);
                const h=changed;
                if(h)P.reflectApply(h,synthesis,[event]);
            });
        }
        return out;
    }
    function check(s){if(s!==synthesis)illegal()}
    class SpeechSynthesis extends P.EventTarget{
        constructor(k){super();assert(k)}
        get onvoiceschanged(){check(this);return changed}
        set onvoiceschanged(f){check(this);changed=handler(f)}
        get speaking(){check(this);return !!running}
        get pending(){check(this);return queue.length>(running?1:0)}
        get paused(){check(this);return paused}
        getVoices(){check(this);return getVoices()}
        speak(u){
            check(this);
            const s=uttered(u);
            if(busy||queue.length>=16)throw new P.DOMException("Speech limit","QuotaExceededError");
            busy=true;
            let accepted,text;
            try{
                text=s.text;
                accepted=host("speak",text,s.lang,s.voice?speakers(s.voice).voiceURI:"",s.rate*1000,s.pitch*1000,s.volume*1000);
            }finally{busy=false}
            const item={__proto__:null,utterance:u,length:text.length};
            if(!accepted){later(()=>fire(item,"error","not-allowed"));return}
            queue[queue.length]=item;start();
        }
        pause(){
            check(this);
            if(!paused&&host("pause")){paused=true;if(running)fire(running,"pause")}
        }
        resume(){
            check(this);
            if(paused&&host("resume")){
                paused=false;
                const item=running;
                if(item){fire(item,"resume");later(()=>finish(item))}else start();
            }
        }
        cancel(){
            check(this);host("cancel");
            const old=arr();
            for(let i=0;i<queue.length;i++)old[i]=queue[i];
            queue.length=0;paused=false;running=null;
            for(let i=0;i<old.length;i++)fire(old[i],"error","canceled");
        }
    }
    const synthesis=new SpeechSynthesis(key);
    const expose=(o,k,v)=>share(o,k,{__proto__:null,value:v,writable:true,configurable:true});
    const names=["Gamepad","GamepadEvent","GamepadButton","GamepadHapticActuator","SpeechSynthesis","SpeechSynthesisVoice","SpeechSynthesisUtterance","SpeechSynthesisEvent","SpeechSynthesisErrorEvent"];
    const values=[Gamepad,GamepadEvent,GamepadButton,GamepadHapticActuator,SpeechSynthesis,SpeechSynthesisVoice,SpeechSynthesisUtterance,SpeechSynthesisEvent,SpeechSynthesisErrorEvent];
    for(let i=nav?0:4;i<names.length;i++)expose(P.global,names[i],values[i]);
    if(nav)expose(nav,"getGamepads",getGamepads);
    share(P.global,"speechSynthesis",{__proto__:null,value:synthesis,configurable:true});
    expose(P.DocumentPrototype,"ariaNotify",ariaNotify);expose(P.ElementPrototype,"ariaNotify",ariaNotify);
    return voices=>{if(voices)getVoices();else if(nav)poll()};
})
