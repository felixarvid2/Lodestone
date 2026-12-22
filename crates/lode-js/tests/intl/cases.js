// What `Intl` writes in many languages, one line each. `expected.txt` is what V8 writes with
// the same CLDR version (Node 22.23.5, CLDR 48.2):
//   TZ=UTC node -e 'process.stdout.write(eval(require("fs").readFileSync("cases.js","utf8")))' > expected.txt
(()=>{
const languages=["sv","en-US","en-GB","de","de-CH","fr","fr-CA","nb","da","fi","is","nl","es","es-MX","it","pt-BR","pt-PT",
    "pl","cs","hu","ro","ru","uk","bg","tr","el","lt","ja","zh-CN","zh-TW","ko","ar-EG","he","hi","en-IN","bn","vi","id","sw"];
const numbers=[[{},-1234567.891],[{style:"currency",currency:"SEK"},1499],[{style:"currency",currency:"USD"},-0.5],
    [{style:"currency",currency:"EUR",currencyDisplay:"name"},2],[{style:"currency",currency:"EUR",currencySign:"accounting"},-1234.5],
    [{style:"percent",maximumFractionDigits:1},0.1234],[{notation:"compact"},1234567],[{notation:"compact",compactDisplay:"long"},-45678],
    [{notation:"compact",style:"currency",currency:"USD"},1.25e9],[{style:"unit",unit:"kilometer-per-hour"},90],
    [{style:"unit",unit:"day",unitDisplay:"long"},3],[{notation:"scientific"},12345]];
const dates=[{},{dateStyle:"full"},{dateStyle:"long",timeStyle:"short"},{dateStyle:"medium"},{dateStyle:"short",timeStyle:"medium"},
    {weekday:"short",day:"numeric",month:"short"},{year:"numeric",month:"long"},{month:"2-digit",day:"2-digit"},
    {hour:"numeric",minute:"2-digit"},{hour:"numeric"},{hour:"numeric",minute:"2-digit",hour12:true},
    {year:"numeric",month:"numeric",day:"numeric",hour:"2-digit",minute:"2-digit",timeZone:"Europe/Stockholm",timeZoneName:"short"}];
const day=Date.UTC(2026,11,3,14,5,9),night=Date.UTC(2024,1,29,3);
const out=[];
for(const l of languages){
    const add=(...values)=>out.push(l+" "+values.join(" | "));
    for(const [o,n] of numbers)add(new Intl.NumberFormat(l,o).format(n));
    for(const o of dates){const f=new Intl.DateTimeFormat(l,{timeZone:"UTC",...o});add(f.format(day),f.format(night))}
    const f=new Intl.DateTimeFormat(l,{dateStyle:"long",timeZone:"UTC"});
    add(f.formatRange(night,night+2*864e5),new Intl.NumberFormat(l,{style:"currency",currency:"SEK"}).formatRange(3,5));
    const r=new Intl.RelativeTimeFormat(l,{numeric:"auto"});
    add(r.format(-1,"day"),r.format(-3,"week"),r.format(2,"month"),r.format(1.5,"hour"));
    add(...["conjunction","disjunction"].map(type=>new Intl.ListFormat(l,{type}).format(["A","B","C"])));
    add(...[0,1,2,3,5,11,1.5].map(n=>new Intl.PluralRules(l).select(n)),...[1,2,3,4,11].map(n=>new Intl.PluralRules(l,{type:"ordinal"}).select(n)));
    const name=(type,code)=>new Intl.DisplayNames(l,{type}).of(code);
    add(name("region","SE"),name("language","pt-BR"),name("language","de-SE"),name("script","Cyrl"),name("currency","USD"),name("dateTimeField","month"));
    add(...["zebra","Ångström","ärta","öl","apa","1","б","Zoo","äpple","cha","czar"].sort(new Intl.Collator(l).compare));
    add((1234.5).toLocaleString(l),new Date(day).toLocaleDateString(l,{timeZone:"UTC"}),1234567n.toLocaleString(l));
}
return out.join("\n")+"\n";
})()
