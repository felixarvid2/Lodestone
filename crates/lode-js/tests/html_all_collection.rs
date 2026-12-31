//! `document.all` and `HTMLAllCollection` (HTML §2.6.4.1): the live collection
//! of every element, its named access and the legacy call operation.
//!
//! The engine has no `[[IsHTMLDDA]]` hook, so `document.all` is callable and
//! compares by its object identity (see the module comment in `collections/all.rs`).

use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};

fn run(html: &'static str, src: &'static str) {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(move || {
            let doc = lode_html::parse_document(html).document;
            let mut c = JsContext::new(Limits::default());
            c.attach_document(Rc::new(RefCell::new(doc))).unwrap();
            let prelude = "const d=document; function ok(v,k){if(!v)throw Error(k)} function throws(name,fn){try{fn()}catch(e){if(e.name===name)return;throw e;}throw Error('missing '+name)}";
            assert_eq!(
                c.eval(&format!("{prelude}\n{src}\ntrue")),
                Ok(Value::Bool(true))
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn document_all_collects_every_element_indexed_and_by_name() {
    run(
        "<!doctype html><body><main><p id=a>one</p><p id=b hidden>two</p></main>",
        r###"
    const all = document.all;
    ok(all === document.all, "same object");
    ok(all instanceof HTMLAllCollection, "instanceof");
    ok(Object.getPrototypeOf(all) === HTMLAllCollection.prototype, "prototype");
    ok(Object.prototype.toString.call(all) === "[object HTMLAllCollection]", "tag");
    ok(all.constructor === HTMLAllCollection, "constructor");
    ok(!Object.hasOwn(d, "all"), "on Document.prototype");
    const desc = Object.getOwnPropertyDescriptor(Document.prototype, "all");
    ok(desc && typeof desc.get === "function" && desc.enumerable && desc.configurable, "getter");
    throws("TypeError", () => new HTMLAllCollection());
    const every = [...d.getElementsByTagName("*")];
    ok(all.length === every.length, "length");
    ok(every.every((e, i) => all[i] === e && all.item(i) === e), "indices");
    ok(all.item() === null && all.item(undefined) === null, "item()");
    ok(all.item("0") === every[0] && all.item(String(every.length - 1)) === every.at(-1), "string indices");
    ok(all.item(every.length) === null && all.item("99999") === null, "missing index");
    ok(all.item("01") === null && all.namedItem("") === null, "not an index");
    ok(typeof all.length === "number" && typeof all.item === "function" && typeof all.namedItem === "function", "members");
    ok(HTMLAllCollection.prototype.item.length === 0 && HTMLAllCollection.prototype.namedItem.length === 1, "lengths");
    ok([...all].length === every.length && [...all][0] === every[0], "iterator");
    ok(!Object.getOwnPropertyNames(all).includes("length"), "no target length");
    ok(!Object.getOwnPropertyNames(all).includes("name"), "no target name");
    "###,
    );
}

#[test]
fn named_access_matches_ids_and_only_all_named_names() {
    run(
        "<!doctype html><body><div id=x></div><a name=y></a><img name=pic><div name=ignored></div><svg id=foreign></svg>",
        r###"
    const x = d.querySelector("div[id=x]"), y = d.querySelector("a"),
          img = d.querySelector("img"), ignored = d.querySelector("div[name=ignored]"),
          svg = d.querySelector("svg");
    const all = d.all;
    ok(all.x === x && all.namedItem("x") === x && all.item("x") === x, "id");
    ok(all.y === y && all.namedItem("y") === y && all.item("y") === y, "a name");
    ok(all.pic === img && all.namedItem("pic") === img && all.item("pic") === img, "img name");
    ok(all.ignored === undefined && all.namedItem("ignored") === null && all.item("ignored") === null, "div name ignored");
    ok(all.foreign === svg && all.foreign instanceof SVGElement, "foreign id");
    ok(all("x") === x && all("y") === y && all("pic") === img, "call");
    ok(all.call === undefined, "not Function.prototype");
    ok(Function.prototype.call.call(all, null, "x") === x, "call ignores this");
    ok(all() === null && all(undefined) === null, "call null");
    const conv = {toString() { return "x" }};
    ok(all(conv) === x && all.item(conv) === x && all.namedItem(conv) === x, "string conversion");
    const n = d.createElement("div"); n.id = "null"; d.body.append(n);
    ok(all.item(null) === n && all.namedItem(null) === n, "null string");
    ok(all.item(undefined) === null, "undefined is missing");
    ok(all.namedItem(undefined) === null, "required undefined is a name");
    "###,
    );
}

#[test]
fn multiple_matches_return_a_live_html_collection() {
    run(
        "<!doctype html><body><a id=multi>a</a><img name=multi>",
        r###"
    const a = d.querySelector("a"), img = d.querySelector("img");
    const all = d.all, found = all.multi;
    ok(found instanceof HTMLCollection && found.length === 2, "collection");
    ok(found[0] === a && found[1] === img, "tree order");
    const byName = all.namedItem("multi");
    ok(byName instanceof HTMLCollection && byName[0] === a && byName[1] === img, "namedItem");
    const byCall = all("multi");
    ok(byCall instanceof HTMLCollection && byCall.length === 2, "call");
    const byItem = all.item("multi");
    ok(byItem instanceof HTMLCollection && byItem.length === 2, "item");
    ok(all.multi !== found, "fresh collection");
    a.remove();
    ok(all.multi === img, "one match is the element");
    img.setAttribute("name", "other");
    ok(all.multi === undefined && all.namedItem("multi") === null, "gone");
    const extra = d.createElement("button");
    extra.setAttribute("name", "multi");
    d.body.append(extra);
    ok(all.multi === extra, "live name");
    "###,
    );
}

#[test]
fn collection_is_live_and_named_properties_are_read_only_own_properties() {
    run(
        "<!doctype html><body><p id=x></p>",
        r###"
    const all = d.all;
    const p = d.createElement("p");
    const before = all.length;
    d.body.append(p);
    ok(all.length === before + 1 && all[before] === p, "grows");
    p.remove();
    ok(all.length === before && all[before] === undefined, "shrinks");
    const x = d.querySelector("#x");
    const keys = Reflect.ownKeys(all);
    ok(keys.slice(0, all.length).every((k, i) => k === String(i)), "indices first");
    ok(keys.includes("x") && !Object.keys(all).includes("x"), "named non-enumerable");
    const desc = Object.getOwnPropertyDescriptor(all, "x");
    ok(desc && desc.value === x && !desc.enumerable && !desc.writable && desc.configurable, "named descriptor");
    ok(!Reflect.set(all, "x", 1) && all.x === x, "readonly");
    ok(!Reflect.defineProperty(all, "x", {value: 1}) && all.x === x, "not redefinable");
    ok(!Reflect.deleteProperty(all, "x") && all.x === x, "not deletable");
    all.expando = 5;
    ok(all.expando === 5 && Reflect.ownKeys(all).includes("expando"), "expando");
    delete all.expando;
    ok(all.expando === undefined, "expando gone");
    const item = d.createElement("a");
    item.id = "item";
    d.body.append(item);
    ok(typeof all.item === "function" && all.namedItem("item") === item, "prototype wins");
    const len = d.createElement("span");
    len.id = "length";
    d.body.append(len);
    ok(typeof all.length === "number" && all.namedItem("length") === len, "length wins");
    "###,
    );
}

#[test]
fn array_index_names_follow_the_canonical_decimal_form() {
    run(
        "<!doctype html><body><div id=00></div><div id=4294967295></div><div id=-0></div>",
        r###"
    const all = d.all;
    ok(all.item("00") === d.querySelector("[id='00']"), "leading zero is a name");
    ok(all.item("4294967295") === d.querySelector("[id='4294967295']"), "2^32-1 is a name");
    ok(all.item("-0") === d.querySelector("[id='-0']"), "negative zero is a name");
    ok(all.item("0") === all[0], "zero is an index");
    ok(all("00") === d.querySelector("[id='00']"), "call canonical");
    "###,
    );
}

#[test]
fn methods_check_the_receiver_before_converting_arguments() {
    run(
        "<!doctype html><body><p id=a></p>",
        r###"
    const all = d.all, A = HTMLAllCollection.prototype, H = HTMLCollection.prototype;
    let conversions = 0;
    const convert = {toString() { conversions++; return "0" }};
    for (const fn of [A.item, A.namedItem]) {
        throws("TypeError", () => fn.call(d.body, convert));
        throws("TypeError", () => fn.call(d.body.children, convert));
        throws("TypeError", () => fn.call({}, convert));
    }
    throws("TypeError", () => Object.getOwnPropertyDescriptor(A, "length").get.call(d.body));
    ok(conversions === 0, "receiver first");
    throws("TypeError", () => A.namedItem.call(all));
    throws("TypeError", () => H.item.call(all, 0));
    throws("TypeError", () => H.namedItem.call(all, "a"));
    ok(A.item.call(all, 0) === all[0] && A.namedItem.call(all, "a") === d.querySelector("#a"), "borrowed");
    "###,
    );
}

#[test]
fn every_document_has_its_own_collection() {
    run(
        "<!doctype html><body><p id=page></p>",
        r###"
    all = d.all;
    const parsed = new DOMParser().parseFromString("<p id=parsed>hi</p>", "text/html");
    ok(parsed.all instanceof HTMLAllCollection && parsed.all !== all, "own object");
    ok(parsed.all.length === parsed.getElementsByTagName("*").length, "own length");
    ok(parsed.all.parsed === parsed.querySelector("#parsed"), "own names");
    ok(all.page === d.querySelector("#page") && all.parsed === undefined, "separate");
    const xml = new DOMParser().parseFromString("<root><a id='x'/></root>", "application/xml");
    ok(xml.all instanceof HTMLAllCollection && xml.all.length === 2, "xml");
    ok(xml.all.x === xml.querySelector("a"), "xml id");
    "###,
    );
}

#[test]
fn many_matches_and_long_names_stay_bounded() {
    run(
        "<!doctype html><body>",
        r###"
    const all = d.all;
    for (let i = 0; i < 200; i++) {
        const a = d.createElement("a");
        a.setAttribute("name", "same");
        d.body.append(a);
    }
    const found = all.same;
    ok(found instanceof HTMLCollection && found.length === 200, "all matches");
    ok(found[0] === d.body.firstChild && found[199] === d.body.lastChild, "tree order");
    const longName = "x".repeat(1 << 20);
    ok(all.namedItem(longName) === null && all(longName) === null, "long name");
    "###,
    );
}

#[test]
fn enumerating_many_distinct_named_elements_resolves_every_key() {
    run(
        "<!doctype html><body>",
        r###"
    const all = d.all;
    const COUNT = 1500;
    const dupA = d.createElement("p"), dupB = d.createElement("p");
    dupA.id = "dup"; dupB.id = "dup";
    d.body.append(dupA, dupB);
    for (let i = 0; i < COUNT; i++) {
        const a = d.createElement("a");
        a.id = "id" + i;
        a.setAttribute("name", "name" + i);
        d.body.append(a);
    }
    const shown = Object.keys(all);
    ok(shown.length === all.length, "keys are indices");
    const names = Object.getOwnPropertyNames(all);
    ok(names.length === all.length + COUNT * 2 + 1, "every name once");
    const first = d.querySelector("#id0"), last = d.querySelector("[id=id" + (COUNT - 1) + "]");
    ok(names.includes("id0") && names.includes("name" + (COUNT - 1)), "names present");
    const descs = Object.getOwnPropertyDescriptors(all);
    ok(descs.id0.value === first && descs["name" + (COUNT - 1)].value === last, "descriptors");
    ok(descs.id0.enumerable === false && descs.id0.writable === false, "descriptor flags");
    ok(descs.dup.value instanceof HTMLCollection && descs.dup.value.length === 2, "many");
    ok(all.namedItem("id" + (COUNT - 1)) === last, "namedItem");
    first.remove();
    ok(Object.getOwnPropertyDescriptor(all, "id0") === undefined, "index invalidated");
    ok(Object.getOwnPropertyDescriptor(all, "id1").value === d.querySelector("[id=id1]"), "still found");
    "###,
    );
}
