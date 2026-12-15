// Only the native bridge can grant activation, access a host, or unmask a device.
(function(P,share,nav,host,later){
    "use strict";
    const key={__proto__:null},str=P.String,freeze=P.freeze,arr=()=>P.setPrototypeOf([],null);
    const read=P.weakMapGet,save=P.weakMapSet,controllers=new P.WeakMap();
    const put=(o,i,v)=>P.defineProperty(o,i,{__proto__:null,value:v,writable:true,configurable:true,enumerable:true});
    const assert=k=>{if(k!==key)throw new P.TypeError("Illegal constructor")};
    const clamp=x=>x<-1000?-1:x>1000?1:x/1000;
    class GamepadButton{
        constructor(k,n){assert(k);this.value=clamp(n);this.pressed=n>=500;this.touched=n>0;freeze(this)}
    }
    class GamepadHapticActuator{
        constructor(k,i){assert(k);save(controllers,this,i);this.type="dual-rumble";freeze(this)}
        async playEffect(type,options={}){
            const index=read(controllers,this);
            if(index===undefined||type!=="dual-rumble")throw new P.TypeError();
            const ok=host("pulse",index,+options.duration,(+options.strongMagnitude||0)*1000,(+options.weakMagnitude||0)*1000);
            if(!ok)throw new P.DOMException("Vibration denied","NotAllowedError");
            return "complete";
        }
        async reset(){return this.playEffect("dual-rumble",{duration:0})}
    }
    class Gamepad{
        constructor(k,row,connected){
            assert(k);
            this.index=row[0];this.id=row[1];this.mapping=row[2]?"standard":"";this.timestamp=row[3];this.connected=connected;
            const axes=[],buttons=[];
            for(let i=0;i<row[4].length;i++)put(axes,i,clamp(row[4][i]));
            for(let i=0;i<row[5].length;i++)put(buttons,i,new GamepadButton(key,row[5][i]));
            this.axes=freeze(axes);this.buttons=freeze(buttons);
            this.vibrationActuator=row[6]&&connected?new GamepadHapticActuator(key,this.index):null;freeze(this);
        }
    }
    class GamepadEvent extends P.Event{
        constructor(type,init){super(type,init);this.gamepad=init.gamepad}
    }
    let prior=arr(),reading=false;
    function getGamepads(){
        if(reading)return freeze([]);
        reading=true;
        try{
            const data=host("pads"),rows=data?P.parse(data):arr(),current=arr(),out=[];
            for(let i=0;i<rows.length;i++)current[rows[i][0]]=rows[i];
            for(let i=0;i<4;i++){
                const prev=prior[i],row=current[i],pad=row?new Gamepad(key,row,true):null;
                if(i<current.length)put(out,i,pad);
                if(prev&&(!row||prev[1]!==row[1]))P.sendWindow(new GamepadEvent("gamepaddisconnected",{__proto__:null,gamepad:new Gamepad(key,prev,false)}));
                if(row&&(!prev||prev[1]!==row[1]))P.sendWindow(new GamepadEvent("gamepadconnected",{__proto__:null,gamepad:pad}));
            }
            prior=current;return freeze(out);
        }finally{reading=false}
    }
    function ariaNotify(message,options={}){host("announce",str(message),options.priority==="high")}
    class SpeechSynthesisVoice{
        constructor(k,v){
            assert(k);this.name=v[0];this.lang=v[1];this.voiceURI=v[2];this.localService=v[3];this.default=v[4];freeze(this);
        }
    }
    class SpeechSynthesisEvent extends P.Event{
        constructor(type,init){super(type,init);this.utterance=init.utterance;this.charIndex=init.charIndex>>>0;this.charLength=init.charLength>>>0;this.elapsedTime=+init.elapsedTime||0;this.name=str(init.name??"")}
    }
    class SpeechSynthesisErrorEvent extends SpeechSynthesisEvent{
        constructor(type,init){super(type,init);this.error=init.error}
    }
    class SpeechSynthesisUtterance extends P.EventTarget{
        constructor(text=""){
            super();this.text=str(text);this.lang="";this.voice=null;this.volume=1;this.rate=1;this.pitch=1;
            this.onstart=this.onend=this.onerror=this.onpause=this.onresume=this.onmark=this.onboundary=null;
        }
    }
    const queue=arr();
    let paused=false,running=false,voices="[]",busy=false;
    function fire(u,type,error){
        const details={__proto__:null,utterance:u,error,charIndex:type==="end"?str(u.text).length:0};
        const e=error?new SpeechSynthesisErrorEvent(type,details):new SpeechSynthesisEvent(type,details);
        P.dispatchEvent(u,e);const h=u["on"+type];if(typeof h==="function")try{P.reflectApply(h,u,[e])}catch{}
    }
    function finish(){
        if(!running||paused)return;
        const u=queue[0];running=false;
        for(let i=1;i<queue.length;i++)queue[i-1]=queue[i];
        queue.length--;fire(u,"end");start();
    }
    function start(){
        if(running||paused||!queue.length)return;
        running=true;fire(queue[0],"start");later(finish);
    }
    class SpeechSynthesis extends P.EventTarget{
        constructor(k){super();assert(k);this.onvoiceschanged=null}
        get speaking(){return running}
        get pending(){return queue.length>(running?1:0)}
        get paused(){return paused}
        getVoices(){
            const text=host("voices")??"[]",data=P.parse(text),out=[];
            for(let i=0;i<data.length;i++)put(out,i,new SpeechSynthesisVoice(key,data[i]));
            if(text!==voices){
                voices=text;later(()=>{const e=new P.Event("voiceschanged");P.dispatchEvent(this,e);
                    const h=this.onvoiceschanged;if(typeof h==="function")P.reflectApply(h,this,[e])});
            }
            return out;
        }
        speak(u){
            if(!(u instanceof SpeechSynthesisUtterance))throw new P.TypeError();
            if(busy||queue.length>=16)throw new P.DOMException("Speech limit","QuotaExceededError");
            busy=true;
            let accepted;
            try{
                accepted=host("speak",str(u.text),str(u.lang),str(u.voice?.voiceURI??""),u.rate*1000,u.pitch*1000,u.volume*1000);
            }finally{busy=false}
            if(!accepted){later(()=>fire(u,"error","not-allowed"));return}
            queue[queue.length]=u;start();
        }
        pause(){if(!paused&&host("pause")){paused=true;if(running)fire(queue[0],"pause")}}
        resume(){if(paused&&host("resume")){paused=false;if(running){fire(queue[0],"resume");later(finish)}else start()}}
        cancel(){
            host("cancel");
            const old=arr();
            for(let i=0;i<queue.length;i++)old[i]=queue[i];
            queue.length=0;paused=running=false;
            for(let i=0;i<old.length;i++)fire(old[i],"error","canceled");
        }
    }
    const expose=(o,k,v)=>share(o,k,{__proto__:null,value:v,writable:true,configurable:true});
    const names=["Gamepad","GamepadEvent","GamepadButton","GamepadHapticActuator","SpeechSynthesis","SpeechSynthesisVoice","SpeechSynthesisUtterance","SpeechSynthesisEvent","SpeechSynthesisErrorEvent"];
    const values=[Gamepad,GamepadEvent,GamepadButton,GamepadHapticActuator,SpeechSynthesis,SpeechSynthesisVoice,SpeechSynthesisUtterance,SpeechSynthesisEvent,SpeechSynthesisErrorEvent];
    for(let i=0;i<names.length;i++)expose(P.global,names[i],values[i]);
    expose(nav,"getGamepads",getGamepads);
    share(P.global,"speechSynthesis",{__proto__:null,value:new SpeechSynthesis(key),configurable:true});
    expose(P.DocumentPrototype,"ariaNotify",ariaNotify);expose(P.ElementPrototype,"ariaNotify",ariaNotify);
})
