{const o=[],t=(n,f)=>{let v;try{v=f();v=v===top?"top":v===self?"self":typeof v=="function"?"function":Object(v)===v&&!Array.isArray(v)?"object":String(v)}catch(e){v=e.name}o.push(n+" "+v)};
for(const k of ["addEventListener2","document","foo","name","location","closed","length","frames","self","top","opener","parent","window","postMessage","focus","blur","close","then","0","1","5","one","two","addEventListener","p","innerWidth","toString","constructor",Symbol.toStringTag,Symbol.toPrimitive])t(String(k),()=>top[k]);
t("same",()=>[top[0]===top.one,top[1]===self,top.frames.two===window,top[2]===top.one,top.length]);
t("tag",()=>Object.prototype.toString.call(top)=="[object Object]"&&1);t("in",()=>"foo" in top);t("in2",()=>"postMessage" in top);t("in3",()=>["one" in top,"0" in top]);t("in4",()=>9 in top);
t("write",()=>{top.foo=1;return "ok"});t("write2",()=>{top.closed=1;return "ok"});t("write3",()=>{top[0]=1;return "ok"});
t("keys",()=>Reflect.ownKeys(top).map(String).sort());t("enum",()=>Object.keys(top));t("proto",()=>Object.getPrototypeOf(top));t("nullproto",()=>Object.setPrototypeOf(top,null)===top);t("ext",()=>Object.isExtensible(top));
const d=(o,k)=>JSON.stringify(Object.getOwnPropertyDescriptor(o,k),(k,v)=>typeof v=="function"?"f":v===undefined?"u":v);
for(const k of ["postMessage","closed","location","top","then"])t("desc "+k,()=>d(top,k));t("desc 0",()=>{const x=Object.getOwnPropertyDescriptor(top,"0");return [x.value===top[0],x.writable,x.enumerable,x.configurable]});t("desc foo",()=>d(top,"foo"));
t("define",()=>Object.defineProperty(top,"q",{value:1}));t("delete",()=>delete top.foo);t("text",()=>""+top);t("json",()=>JSON.stringify(top));t("clone",()=>structuredClone(top));
const l=top.location;for(const k of ["href","host","replace","assign","reload","toString","then","foo",Symbol.toStringTag])t("location."+String(k),()=>l[k]);
t("l.write",()=>{l.host="x";return "ok"});t("l.keys",()=>Reflect.ownKeys(l).map(String).sort());for(const k of ["href","replace"])t("l.desc "+k,()=>d(l,k));t("l.text",()=>""+l);t("l.proto",()=>Object.getPrototypeOf(l));
Promise.resolve(top).then(w=>{o.push("promise "+(w===top));top.postMessage(o.join("\n"),"*")})}
