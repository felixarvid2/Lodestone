// CSS namespace members available before the optional geometry bindings.
(function(supports){
    "use strict";
    const def=Object.defineProperty,str=String,E=DOMException;
    const expose=(o,k,value)=>def(o,k,{__proto__:null,value,configurable:true,writable:true,enumerable:o===ns});
    const code=Function.call.bind(String.prototype.charCodeAt),hex=Function.call.bind(Number.prototype.toString);
    const ns=globalThis.CSS??{};
    const Invalid=TypeError;
    function string(value){
        if(typeof value==="symbol")throw new Invalid("Expected CSS text");
        return str(value);
    }
    expose(ns,"supports",function(condition){
        if(!arguments.length)throw new Invalid("Missing CSS condition");
        const text=string(condition);
        return arguments.length>1?supports(text,string(arguments[1])):supports(text);
    });
    expose(ns,"escape",function(v){
        if(!arguments.length)throw new Invalid("Missing identifier");
        const s=string(v);let out="";
        if(s.length>16384)throw new E("Identifier too long","QuotaExceededError");
        for(let i=0;i<s.length;i++){
            const n=code(s,i),digit=n>=48&&n<=57;
            if(!n)out+="\ufffd";
            else if(n<32||n===127||digit&&(!i||i===1&&s[0]==="-"))out+="\\"+hex(n,16)+" ";
            else if(n===45&&s.length===1)out+="\\-";
            else if(n>=128||n===45||n===95||digit||n>=65&&n<=90||n>=97&&n<=122)out+=s[i];
            else out+="\\"+s[i];
        }
        return out;
    });
    expose(globalThis,"CSS",ns);
})
