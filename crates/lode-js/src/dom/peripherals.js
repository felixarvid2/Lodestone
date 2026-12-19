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
            put(this,"value",clamp(n));put(this,"pressed",n>=500);put(this,"touched",n>0);
            freeze(this);
        }
    }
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
        constructor(k,i){assert(k);save(controllers,this,i);put(this,"type","dual-rumble");freeze(this)}
        playEffect(type,options={__proto__:null}){return pulse(this,type,options)}
        reset(){return pulse(this,"dual-rumble",{__proto__:null,duration:0})}
    }
    const pads=new P.WeakMap(),eventPads=new P.WeakMap();
    class Gamepad{
        constructor(k,row,connected,actuator){
            assert(k);
            put(this,"index",row[0]);put(this,"id",row[1]);put(this,"mapping",row[2]?"standard":"");
            put(this,"timestamp",row[3]);put(this,"connected",connected);
            const axes=[],buttons=[];
            for(let i=0;i<row[4].length;i++)put(axes,i,clamp(row[4][i]));
            for(let i=0;i<row[5].length;i++)put(buttons,i,new GamepadButton(key,row[5][i]));
            put(this,"axes",freeze(axes));put(this,"buttons",freeze(buttons));
            put(this,"vibrationActuator",actuator);save(pads,this,true);freeze(this);
        }
    }
    class GamepadEvent extends P.Event{
        constructor(type,init){
            super(type,init);
            const pad=init?.gamepad;
            if(!read(pads,pad))illegal();
            save(eventPads,this,pad);
        }
        get gamepad(){return read(eventPads,this)??illegal()}
    }
    function notifyPad(type,pad){
        const event=P.setPrototypeOf(new P.Event(type),GamepadEvent.prototype);
        save(eventPads,event,pad);
        P.sendWindow(event);
    }
    function getGamepads(){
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
            put(this,"name",v[0]);put(this,"lang",v[1]);put(this,"voiceURI",v[2]);
            put(this,"localService",v[3]);put(this,"default",v[4]);freeze(this);
        }
    }
    function fillSpeech(event,u,index,length,time,name){
        put(event,"utterance",u);put(event,"charIndex",index);put(event,"charLength",length);
        put(event,"elapsedTime",time);put(event,"name",name);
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
    class SpeechSynthesisErrorEvent extends SpeechSynthesisEvent{
        constructor(type,init){
            super(type,init);
            const code=str(init.error);
            if(!P.regexpExec(/^(canceled|interrupted|audio-busy|audio-hardware|network|synthesis-unavailable|synthesis-failed|language-unavailable|voice-unavailable|text-too-long|invalid-argument|not-allowed)$/,code))illegal();
            put(this,"error",code);
        }
    }
    class SpeechSynthesisUtterance extends P.EventTarget{
        constructor(text=""){
            super();save(utterances,this,true);
            put(this,"text",str(text));put(this,"lang","");put(this,"voice",null);
            put(this,"volume",1);put(this,"rate",1);put(this,"pitch",1);
            const events=["start","end","error","pause","resume","mark","boundary"];
            for(let i=0;i<events.length;i++)put(this,"on"+events[i],null);
        }
    }
    const queue=arr();
    let paused=false,running=null,voices="[]",busy=false;
    function fire(item,type,error){
        const u=item.utterance,proto=error?SpeechSynthesisErrorEvent.prototype:SpeechSynthesisEvent.prototype;
        const event=P.setPrototypeOf(new P.Event(type),proto);
        fillSpeech(event,u,type==="end"?item.length:0,0,0,"");
        if(error)put(event,"error",error);
        P.dispatchEvent(u,event);
        try{
            const h=u["on"+type];
            if(typeof h==="function")P.reflectApply(h,u,[event]);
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
                const h=synthesis.onvoiceschanged;
                if(typeof h==="function")P.reflectApply(h,synthesis,[event]);
            });
        }
        return out;
    }
    function check(s){if(s!==synthesis)illegal()}
    class SpeechSynthesis extends P.EventTarget{
        constructor(k){super();assert(k);put(this,"onvoiceschanged",null)}
        get speaking(){check(this);return !!running}
        get pending(){check(this);return queue.length>(running?1:0)}
        get paused(){check(this);return paused}
        getVoices(){check(this);return getVoices()}
        speak(u){
            check(this);
            if(!read(utterances,u))illegal();
            if(busy||queue.length>=16)throw new P.DOMException("Speech limit","QuotaExceededError");
            busy=true;
            let accepted,text;
            try{
                text=str(u.text);
                accepted=host("speak",text,str(u.lang),str(u.voice?.voiceURI??""),u.rate*1000,u.pitch*1000,u.volume*1000);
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
    return voices=>{if(voices)getVoices();else if(nav)getGamepads()};
})
