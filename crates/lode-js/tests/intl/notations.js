// Numbers with a power of ten and a word that has a plural. Not here: a compact number that is
// rounded, whose plural V8 takes from the digits before rounding.
(()=>{const o=[];for(const l of ["en","sv","de","fr","es","pl","ru","ar","lv","pt"])for(const no of ["scientific","engineering","compact"])for(const u of ["bit","day","kilometer"])for(const n of [0,1,2,5,10,21,1e3,1e4,1e6,12345,1.5e6,1e7,.1,.01,.001,.25]){if(no==="compact"&&n===12345)continue;o.push([l,no,u,n,new Intl.NumberFormat(l,{style:"unit",unit:u,unitDisplay:"long",notation:no}).format(n)].join(" "))}
for(const l of ["en","fr","pl"])for(const no of ["scientific","engineering"])for(const n of [1,1e3,1e6,.1])o.push([l,no,n,new Intl.NumberFormat(l,{style:"currency",currency:"USD",currencyDisplay:"name",notation:no}).format(n),new Intl.PluralRules(l,{notation:no}).select(n)].join(" "));
for(const l of ["fr","es","it","pt","en","pl"])for(const n of ["standard","compact","scientific","engineering"])
o.push(l+n+[0,.1,1,1.2,1e3,1234567,1e6,2e6,1e7].map(x=>new Intl.PluralRules(l,{notation:n}).select(x)).join());
for(const n of ["standard","scientific"])o.push(JSON.stringify(new Intl.PluralRules("fr",{notation:n}).resolvedOptions()));
return o.join("\n")})()
