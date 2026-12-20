// Probe value coercion, saved attributes, and mutation records in the same realm.
(() => {
    const d = document, e = d.createElement("a"), log = [];
    e.setAttribute("title", "first");
    const a = e.getAttributeNode("title");
    const mo = new MutationObserver(() => {});
    mo.observe(e, {attributes:true, attributeOldValue:true});
    a.value = null;
    log.push(a.nodeValue);
    a.nodeValue = undefined;
    log.push("["+a.value+"]");
    a.textContent = 7;
    log.push(e.getAttribute("title"), a === e.attributes[0]);
    a.value = {toString(){
        e.removeAttribute("title");
        e.setAttribute("title","new");
        return "old";
    }};
    log.push(a.value, a.ownerElement === null, e.getAttribute("title"));
    a.nodeValue = "private";
    log.push(a.textContent, e.getAttribute("title"));
    const records = mo.takeRecords();
    log.push(records.length, records.map(r => "["+r.oldValue+"]").join(""));
    const other=d.implementation.createHTMLDocument();
    const b=e.attributes[0];
    b.textContent = {toString(){ other.adoptNode(e); return "moved" }};
    log.push(b.ownerDocument===other,b.ownerElement===e,b.value,e.getAttribute("title"));
    return log.join("|");
})()
