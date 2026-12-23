# Adding a JavaScript binding (`lode-js`, D17)

Status: written 2026-12-08 with the core DOM bindings (ADR D17 in [../DECISIONS.md](../DECISIONS.md)).
Read [JS_GATE.md](JS_GATE.md) for the engine, the limits, the identity map and the pins; this page is
the how-to. The code is `crates/lode-js/src/dom.rs` and `crates/lode-js/src/dom/`; the tests are
`crates/lode-js/tests/dom_core.rs` (core) and `dom_wrappers.rs` (wrapper layer).

Bindings are written by hand over Boa's `ConstructorBuilder` and native functions, with the helpers
below. They are not generated from Web IDL (D17); write each member as the IDL says and cite the
spec section in a comment when the behaviour is not obvious.

## Where things go

| File | What |
|---|---|
| `dom.rs` | The shared state (`Shared`, `NodeWrapper`, `wrap`, `read`), the helpers every binding uses, the caps, `install` |
| `dom/interfaces.rs` | The list of interfaces and their prototype chain; the only file that knows the chain |
| `dom/node.rs` | Read-only `Node`, `Element`, `Document` members and the attribute methods |
| `dom/tree.rs` | Creation and mutation (`createElement`, `appendChild`, `textContent` setter), validity checks |
| `dom/markup.rs`, `dom/markup/` | HTML fragment insertion and serialization, inert `DOMParser` documents |
| `dom/forms.rs` | Live and default values on inputs and textareas, input checkedness |
| `dom/lookup.rs` | `getElementById`, `getElementsBy*`, `querySelector*` |
| `dom/collections.rs` | `HTMLCollection` and `NodeList` (one native type behind an indexing `Proxy`) |
| `dom/errors.rs` | `DOMException` |

A new interface family gets its own module `dom/<name>.rs`, declared in `dom.rs` (`mod <name>;`),
with a `<interface>_members(b: &mut Builder<'_>)` function per interface it adds members to.

## Adding a member to an existing interface

1. Write the native function with the `Native` signature
   `fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>`.
2. Register it in the `*_members` function of that interface:
   `method(b, "name", length, f)` for a method, `getter(b, "name", f)` for a read-only attribute,
   `accessor(b, "name", get, set)` for a read-write one. `length` is the number of declared
   parameters (`Function.length`).
3. Add a test (see "Tests").

Put the member on the interface the IDL puts it on: `Node.prototype` for `nodeType`, `Element.prototype`
for `getAttribute`, `Document.prototype` for `createElement`. A mixin (`ParentNode`, `ChildNode`) is a
`*_members` function that several interfaces call (`lookup::parent_node_members`,
`tree::child_node_members`).

## Adding an interface

In `dom/interfaces.rs`, `install`:

```rust
let my = define(ctx, "MyInterface", Some(&parent), my_module::my_interface_members)?;
```

`define` creates the constructor (calling it throws `TypeError: Illegal constructor`), sets the
prototype chain (`MyInterface.prototype -> parent.prototype`, `MyInterface -> parent` for statics),
lets the closure add the members and registers the global (writable, configurable, not enumerable).
Then add the prototype to `Protos` (`dom.rs`) if wrappers or host-created objects use it, and, for a
node kind, pick it in `wrap`. A constructible interface (`new Foo()`) needs its own
`ConstructorBuilder` with a real constructor function instead of `define`; `DOMException` in
`errors.rs` is the example (`this` of a native constructor is the new target).

### `EventTarget` and events

`EventTarget` is inserted: `Node` inherits from it and so does `window` (the global's prototype is
set in `events::finish_install`). Listeners are not stored in the wrapper (it may be collected):
`events.rs` keeps a `Store` keyed by `Tk::Node(NodeId)` / `Tk::Window`, traced by the collector and
purged when the host frees a node, and per-object `EventTargetData` for `new EventTarget()`. Never
keep a script object in an untraced `Rc`.

**Adding an event type the host dispatches** (say `dblclick`):

1. If it needs members that no existing interface has, add the interface in `event_types.rs`: a
   `Kind` variant, the fields in `EvState`, a constructor (copy `MouseEvent`'s: dictionary read with
   the `*_member` helpers, `new.target` prototype), getters through `getter(b, ..., with_kind(...))`
   and a line in `install`. A type that fits `Event`, `MouseEvent`, `KeyboardEvent` or `FocusEvent`
   needs nothing here.
2. If it has an `on*` attribute or property, add the name to `HANDLER_EVENTS` in
   `event_handlers.rs` (`BODY_EVENTS` if `<body>` reflects it to `window`). The accessors are
   generated from that list.
3. Let the host build it: `lode_js::dom::HostEvent` carries the plain data (`kind`, type, flags,
   coordinates, key, related node); `JsContext::dispatch_event(HostTarget, &HostEvent)` returns
   whether it was **not** canceled.
4. In `lodestone/src/dom_events.rs` add the call at the input's place (before the default action,
   skipping it when the call returns `false`) and a row in the table at the top of that file.
5. Test in `crates/lode-js/tests/dom_events.rs` (host dispatch through `dispatch_event`, with and
   without a listener) and `crates/lodestone/tests/dom_events.rs` (input to listener, and the
   canceled default).

## The receiver and the arguments

Never trust `this`. The helpers return `TypeError: Illegal invocation` for the wrong receiver and
`InvalidStateError` for a node that no longer exists:

| Helper | Receiver it accepts |
|---|---|
| `this_wrapper(this)` | any node wrapper; gives `(NodeId, Rc<Shared>)` |
| `this_element(this)` | an element |
| `this_document(this)` | the document node |
| `this_parent_node(this)` | an element or the document (the `ParentNode` methods) |
| `collections::this_collection` | an `HTMLCollection` or `NodeList` (also through its proxy) |

Arguments: `arg_string(args, i, ctx)` is WebIDL `DOMString` conversion (`undefined` becomes
`"undefined"`); `arg_string_required(args, i, ctx, "method")` also throws the `TypeError` WebIDL
specifies when the call has too few arguments (use it for every required parameter);
`arg_node(shared, &value, "parameter 1")` takes a node wrapper of the same document (`TypeError` for
anything else, `WrongDocumentError` for a node of another document; insertions adopt it first, see `tree/copy.rs`) and `arg_node_opt` is the
nullable form (`null` and `undefined` give `None`). Convert every argument **before** borrowing the
document: `ToString` runs script (`toString` of an object), and script must never run while the
document is borrowed.

For movable receivers, check the interface before conversion, then resolve the wrapper
again once all conversions have finished. For example, the name or value passed to
`setAttribute` can adopt an ancestor during `toString`. Use the final document and
node ID together for the entire lookup or edit.

## Reading and writing the document

- Read: `read(&shared, id, |doc| ...)` borrows the document, checks `id` is alive (stale gives
  `InvalidStateError`) and runs the closure. For several nodes use `shared.doc()?` and check each id
  (`doc.get(id).is_none()` means stale).
- Write: `let mut doc = shared.doc_mut()?;` then only `lode_dom::Document` mutation methods
  (`append_child`, `insert_before`, `detach`, `set_attribute`, `set_text`, `create_*`). They record
  the mutation log, which is how the engine learns what to restyle. Never edit tree links or data
  any other way, and never write a node without going through the log.
- Do all checks **before** the first change, so a call that throws leaves the tree as it was (see
  `tree::validate`).
- Do not call `wrap` (it needs the document mutably to pin) while holding the borrow: drop the borrow
  first, as `tree::create` does.
- A borrow that fails means the host holds the document; the helpers turn that into
  `InvalidStateError`. Do not `unwrap` or `expect` a borrow.

## Returning nodes: identity and pins

Return nodes with `wrap(&shared, id)` / `wrap_opt(&shared, Option<NodeId>)` (`null` for `None`). It
returns the existing JS object of a live node or creates one (prototype by node kind) and takes one
pin; the finalizer queues the unpin and `JsContext::sweep_wrappers` releases it (see "Pins" in
`dom.rs` and JS_GATE.md). So `a.parentNode === a.parentNode`, and a node that only script can reach
stays alive across `Document::collect`.

A live collection holds a traced reference to the wrapper of its root. The wrapper owns
the pin. Resolve the wrapper after argument conversion and use the same arena for the
lookup and for wrapping the result. `adoptNode` can change both the document and the
node ID of the root, including when an ancestor moves.

Code that retains bare node IDs across calls must pin them at creation and queue the
unpins for the next sweep. Static lists share a pin per distinct match. Their fixed
membership can span multiple documents after adoption, even if a nested match has
never had a wrapper. The per-document index holds only weak references. A transfer
moves the pin to the new ID, and dropping the last member reference queues the
unpin with `release_later`. Neither operation runs script. A finalizer must never
borrow the document.

## Errors

| Situation | Throw |
|---|---|
| Wrong receiver | `TypeError` "Illegal invocation" (`illegal()`) |
| Too few arguments, an argument of the wrong type | `TypeError` (`type_error(...)`, `arg_string_required`, `arg_node`) |
| A DOM rule | a `DOMException`: `shared.exc("HierarchyRequestError", "message")` |
| A node that no longer exists, the host holds the document | `shared.stale()`, `shared.busy()` (`InvalidStateError`) |
| A bad name | `InvalidCharacterError` |
| A bad selector or other syntax | `SyntaxError` (the DOMException, code 12; not the JS `SyntaxError`) |
| A cap was hit | `QuotaExceededError` for node and text caps (the older attribute caps are `RangeError`) |

`shared.exc(name, message)` builds a `DOMException` (an object that inherits from `Error.prototype`,
with `name`, `message` and the legacy `code` from the DOM Standard's table in `dom/errors.rs`; add a
name there if it is missing). It is a throwable `JsError`; return it with `Err(...)`. At the top
level `JsError::Thrown` reads `"Name: message"`. Keep messages short and free of untrusted input
beyond a truncated selector or name.

## Caps

Every size or count a script can grow gets a named constant in `dom.rs`, documented there and in
[../SECURITY_MODEL.md](../SECURITY_MODEL.md), and a test that hits it (`caps`, `tree_depth_is_capped`,
`text_size_is_capped` in `dom_core.rs`). Current ones: `MAX_DOC_NODES`, `MAX_TEXT_BYTES`,
`MAX_TREE_DEPTH`, `MAX_SELECTOR_BYTES`, `MAX_ID_SCAN` and the attribute caps. Rules of thumb: a native
call does work proportional to the document at most (a binding that is quadratic in the document is a
bug, even if the script loop limit would eventually stop it); a result that can be as large as the
document (a `NodeList`) is bounded by the document; never allocate from a number a script chose without
checking it first. The matcher behind `querySelector` has its own work budget
(`lode_css::QUERY_BUDGET_BASE`) and reports `QuotaExceededError` when it runs out rather than a
partial answer.

## Collections

`HTMLCollection` (live) and `NodeList` (static) are `collections::Collection` objects behind a
`Proxy` that provides `list[i]`, `i in list` and enumerable own indices. A private
handler shared within the realm is allocated on first use. Virtual slots must never
collide with real expandos. Reject indexed definitions and writes on a read-only
list, deletion of a present index and attempts to make the proxy non-extensible.
The private interface tag determines whether the list supports named lookup and
whether `length`, `item` and `namedItem` accept the receiver. Check it before
converting arguments. Never infer it from the public prototype, the current
contents or whether the list uses the static representation.
A named property is visible only if the name does not shadow an index, an
expando or an inherited member. The own-key list uses collection order, ID
before HTML name, and keeps only the first occurrence. Collect candidates
before checking visibility because a prototype lookup can run page code.
Descriptor reads for an enumeration can reuse one first-match table per
realm. A form association or selection change can leave the tree revision
unchanged, so these lists recheck the current state.
Use the original Array value iterator on the public proxy for both interfaces.
For tables, anchors, options and labels the document may keep one computed list
of IDs. Validate the query kind, root, tree revision and form association revision
before use. Recompute selected options on each read because selection can change
independently of these inputs.

The per-document form index relies on both `tree_revision` and
`form_association_revision`. It reuses the control IDs returned by the
core for the last form and stores no control values. A custom element
upgrade can introduce a new associated control without a tree edit.
Form lookup drops the optional name index above 1 MiB of distinct names
and scans the same controls. A radio value read always checks the
current state, even on a name hit.

The specialized form proxies follow the same rules except for option writes, which
go through the select edit hook. Create a list with `new_by_tag_name`,
`new_by_class_name` or `new_static_list`; to add another live query add a `Source` variant and its
`matches` arm. The proxy's handler has no prototype (built with the intrinsic `Proxy` constructor,
not `JsProxy::builder`, whose handler inherits from `Object.prototype`; see "JavaScript shims").
Live children, tag, class, name and link queries store one forward position
and the length when known. A loop reading increasing indices and `length`
takes at most two walks of an unchanged tree. Going backwards restarts the
walk. The root wrapper pins its component. Check its current document,
node ID and `Document::tree_revision()` on every read, including a cache
hit. The revision changes on host edits even if the mutation log is off.
Never use this cursor for a query that can change on form state alone,
such as selected options. `this` of a collection method may be the proxy:
use `this_collection`.

## JavaScript shims

Some bindings are trusted JavaScript (`dom/**/*.js`, `user_timing.js`) evaluated by Rust. Page code
runs in the same realm and can change `Object.prototype` before a shim's function is called, so any
object a shim hands to an engine operation that reads it with `[[Get]]` has no prototype:

- every `Proxy` handler (`new ProxyCtor(target, {__proto__: null, get(t, k, r) {...}})`): a missing
  trap is looked up on the handler, and an inherited one would be page code called with the
  internal target;
- every property descriptor passed to `Object.defineProperty` / `defineProperties` /
  `Reflect.defineProperty` and every descriptor a `getOwnPropertyDescriptor` trap returns
  (`{__proto__: null, value, ...}`; a forwarded `Reflect.getOwnPropertyDescriptor` result gets its
  prototype set to `null`), and the descriptor a `defineProperty` trap receives before the trap reads
  it (the engine makes a fresh one with `Object.prototype`);
- lookup tables indexed by a page-chosen name that gate a check (canvas `options`).

A trap that forwards a read or a write passes on the receiver (`Reflect.get(t, k, receiver)`,
`Reflect.set(t, k, v, receiver)`), so that an accessor sees the public object rather than the
target; a Rust trap does the same (`collections::trap_get` calls the original `Reflect.get` with the
proxy), and Rust finds the object behind a proxy in a weak map, never by asking `this` for a key (a
page `Proxy` passed as `this` would see the key).

**Call time.** Page code can also replace built-ins after the shims are installed:
`Array.prototype` methods and its `Symbol.iterator`, index accessors on `Array.prototype`,
`Function.prototype.bind`/`call`/`apply`, the `Reflect` and `Object` statics, `Map`, `Set`,
`WeakMap` and `WeakSet` methods and accessors. A shim never hands an internal object (a proxy
target, a state record, a private map or set, an array that is not returned to the page) to one of
them:

- call built-ins captured before any page script: uncurried at install in an eager shim
  (`const get = Function.call.bind(WeakMap.prototype.get)`, then `get(map, key)`; never
  `map.get(key)`, `map.size` or `for (... of map)` on a private map), from the primordials record
  `P` in a lazy one (add what is missing to `primordials.js`);
- no spread, `for`-`of` or destructuring over an internal array (they call the page's
  `Symbol.iterator`; Boa's array-literal spread also writes with `[[Set]]`, which runs index
  setters on `Array.prototype`), and no method call on one (`a.push`, `a.slice`, `a.map`): index
  loops instead;
- an internal array that is written by index or read past its end has no prototype
  (`Object.setPrototypeOf([], null)`), or is written with `Object.defineProperty`, so that an index
  accessor on `Array.prototype` is never reached; an `ownKeys` trap returns such an array;
- state records have no prototype (`{__proto__: null, ...}`), so that an accessor on
  `Object.prototype` neither sees the record nor supplies a missing field;
- whatever goes to `JSON.stringify` (the options of a canvas draw command) has no prototype, records and
  arrays alike, since it reads `toJSON` of every object;
- a function bound to an internal object, or called with it as `this`, is one of the shim's own
  (a member list decides which names are served from the target; the rest are read with the public
  receiver, as `sheets.js` does for a rule's style).

Built-ins called on objects the page already has (an element, the public proxy, a page argument)
need none of this. `crates/lode-js/tests/call_time_builtins.rs` replaces these built-ins with
recording wrappers, uses the CSSOM, canvas, `classList`, `dataset`, `attributes`, inline style,
collections, URLPattern, fonts, Typed OM, validation, fetch, XHR, abort, file reader, blob, data transfer, structured clone, cookie store, highlights, custom elements and the timeline, and checks that every object a page function received is one the page could reach,
and that the results are those of an unpatched context; extend it when adding a shim with
internal state. `crates/lode-js/tests/inherited_traps.rs`
puts recording trap functions and descriptor-key accessors on `Object.prototype` and exercises each
proxy-backed object; extend it when adding one. The same holds for a `Proxy` made in Rust: do not
use Boa's `JsProxy::builder` (its handler inherits from `Object.prototype`); see `collections::make`. Lazily installed shims follow the stricter rules in
[JS_GATE.md](JS_GATE.md) ("Lazy bindings").

## Tests

Script in, DOM state or value out. In `crates/lode-js/tests/`:

```rust
fn throws_on_a_wrong_name() {
    big_stack(|| {                       // a 64 MiB stack, like a page script's thread
        let f = fixture();               // a small hand-built Document behind Rc<RefCell<..>>
        let mut c = ctx_with(&f);        // JsContext::new(Limits::default()) + attach_document
        yes(&mut c, "document.createElement('p') instanceof HTMLElement");
        dom_error(&mut c, "document.createElement('a b')", "InvalidCharacterError", 5);
        assert_eq!(f.doc.borrow().live_count(), /* ... */);   // the Rust side sees the same data
    });
}
```

Cover for every member: the happy path, the wrong receiver, a missing and a wrongly typed argument,
each `DOMException` it can throw (check `instanceof DOMException`, `name` and `code`), a stale
node, the host holding the document, each cap, and, for mutators, the **mutation log**
(`doc.enable_mutation_log()` then `take_mutations().records`) and that a refused call logs nothing.
For anything that creates many nodes, check that pins balance (`is_pinned`, `collect_garbage`,
`Document::collect`) as `pins_and_sweeps_balance_after_many_nodes` does. Run everything under the
default `Limits`; do not raise them to make a test pass.

## What is not done (as of D17)

`DocumentFragment` and `template.content`, `Attr`/`attributes` (with `createAttribute` and `setAttributeNode`),
`parentElement`, `childNodes`, `children`, `lastChild`, `previousSibling`,
`id`/`className`/`classList`, `style`,
`CharacterData.data`, `cloneNode`, `contains`, `matches`, `closest`,
`document.title`. Each is a normal addition following this page.
