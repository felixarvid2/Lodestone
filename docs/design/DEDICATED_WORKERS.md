# Dedicated workers

Dedicated workers, classic and module: `new Worker(url, {type, credentials, name})` for a
document's own `blob:` URLs and for same-origin network URLs. Scripting must be enabled. The page
binding installs lazily. A worker whose script cannot be loaded, or is not admitted, gets an
`error` event.

## The worker's context

A worker runs on a thread of its own, in an event loop with its own microtask queue, timers and
clock. Its context has the same bindings as a page's, installed over an empty private document,
and then `workers/scope.js` deletes every global that is not on its list, before the worker's
script. So `EventTarget`, `fetch`, `XMLHttpRequest`, `AbortSignal`, streams, `Blob`, `URL`, `crypto`,
`performance`, `MessageChannel`, `Intl`, `indexedDB`, `WebSocket`, `EventSource` and `FontFace` are
the code that pages use, and no DOM, CSS, web storage, `BroadcastChannel` or nested `Worker` is left. What remains is
bound to the empty document. The global object inherits from `DedicatedWorkerGlobalScope`,
`WorkerGlobalScope` and `EventTarget`, and has `self`, `name`, `origin`, a read-only `location`,
`navigator` (identity, languages, `onLine`), `postMessage`, `close` and `importScripts`.

Not supported: nested workers, JSON and CSS modules in a worker, `URL.createObjectURL` in a worker, `data:` worker URLs,
`SharedArrayBuffer` and `Atomics`, and `messageerror` in the page.

## Everything outside the thread goes through the page

The executor holds one pipe. It has no fetcher, no window tree and no handle of the page's
context: only owned data crosses. The page takes one item per task and does the work itself:

| From the worker | What the page does |
| --- | --- |
| a message | dispatches it at the `Worker` object |
| a message on a port, a closed port | the same on its own port, in the window tree |
| a `fetch()` or `XMLHttpRequest`, an abort | makes the request as its own |
| a `WebSocket` or an `EventSource`: opened, sent on, closed | holds the connection and sends its events back |
| a font of a `FontFace` with a `url()` | fetches it as a font and sends the bytes back |
| a script for `importScripts`, a module | fetches it and sends the text back |
| an uncaught error | an `error` event with `message` and `filename`; logged unless cancelled |
| a console message | hands it to the page's console |

So the page's CSP, resource policy, origin, referrer, mixed content rules and the cap of 256
requests per document apply to a worker without a second implementation. The page checks a
request again even though the worker already did, and drops the flags a worker may not set. The
page records which of its requests belong to a worker, and forwards their responses to it.

**Ports.** The page stays the owner of a port that it transfers to a worker, and records which
worker holds it under which key. A message for the port goes on into the pipe. A channel made in a
worker lives there; when one end is transferred to the page, the page makes a pair of its own and
bridges it to the end that stayed. A message that was already waiting in the port follows.

**`importScripts`** blocks the worker's thread, never the page. The wait does not count against
the script deadline. It ends when the script arrives or fails, when the worker is terminated, or
after 60 s. All scripts are fetched, in order, before the first one runs. An error thrown by a
script of another origin is a `NetworkError` without its text.

## Modules

`{type: "module"}` runs the script as a module: strict, its own scope, `this` undefined, top-level
`await`, `import.meta.url` the response URL, static and dynamic `import`. A classic worker has
`import()` too. There is no import map in a worker, so a bare specifier is a `TypeError`.
`importScripts` throws a `TypeError` in a module worker.

The worker's thread holds the module map and drives the graph (`workers/graph.rs`); the page only
fetches. The thread scans a source for its static imports, asks the page for each module it does
not have (at most 16 at a time), and gives the engine a graph only when all of it has arrived. An
`import()` is a graph of its own, and the engine resumes when it is complete. Each module is
evaluated once per worker, cycles included. The thread sleeps while it waits, so the network's
time is not a task's: no deadline runs, `terminate()` and the document's end wake it and abort the
page's requests, and the page never waits.

A module request has destination script (CSP `script-src`, like `importScripts`), mode `cors`,
and the worker's `credentials` option (`same-origin` unless said otherwise), which the worker's
own script is requested with too. It needs a successful status and a JavaScript MIME type. The
page's referrer and referrer policy apply. `worker-src` governs only the worker's own script
here; the HTML standard gives a module worker's static imports the destination `worker`, which
would put them under `worker-src` too (a gap where a policy's two lists differ).

The worker's script runs once its static graph is complete. A graph that cannot be fetched is one
`error` event and no script, and so is one that does not parse or link (with the error's text).
An error thrown by the evaluation, also after an `await`, is an uncaught error like any other and
the worker goes on. Messages wait until the evaluation has started; while it is suspended at a
top-level `await` they are delivered, so one for which no listener is set by then is lost, as the
standard has it.

A worker loads at most 1024 modules and makes at most 1024 `import()` requests that need the
loader, and its module sources together are at most the page's script budget (24 MiB with
`ScriptLimits::renderer()`); one source is at most as large as a page's script.

## Owner and lifetime

Each document context owns a private table of monotonically numbered routes. The route itself
identifies the document generation: a fresh document cannot look up an old pipe. The view and its
frames share counters on their wake hub. The host rotates through the document's routes, taking
one startup or reply at a time. Busy workers schedule a 5 ms pump fallback, and a reply wakes the
view directly. Worker startup, execution and messaging never hold page or iframe load open; a
worker's requests do, like the page's own. `View::pending_subresources()` includes active worker
queues so an embedder can drain finite work. For a page that keeps exchanging messages, use the
`LoadFinished` event to observe load completion and pump on wakeups.

An uncaught error does not end a worker. A deadline, the loop limit or a microtask cap does, as it
ends scripting for a page. Termination and document teardown invalidate the route, discard its
queues, abort its requests and close its ports, without joining the thread. A script that is running
when its worker is terminated runs on until its task ends or meets its deadline, without a way to
send anything. Closing from the worker lets the running task finish, and preserves what it
posted. The worker releases its reservation after dropping the context, including on an unwind.

## Limits

- Four live workers per view across frames, including starting and stopping workers. Each executor
  requests a 64 MiB stack.
- The creator's script limits: with `ScriptLimits::renderer()` 10 s per task. A main script and an
  imported one are at most 16 MiB, the cap of a scripted response.
- 16,384 queued messages and 64 MiB of clone data across the entire view in both directions combined,
  port messages included. The sender reserves space before following getters and returns unused
  space immediately. Delivery, cancellation and errors return the charge. The existing clone graph
  limits are 16 MiB per message, 262,144 entries and 64 levels, as between windows.
- 256 `FontFace` objects per worker, 16 MiB a font and 64 MiB together. What a socket sends or
  receives counts as messages do.
- When a worker is behind and its queue is full, the events of its sockets and event sources wait, and
  the host stops reading those connections until the worker has caught up.
- 1024 items of any kind waiting for the page per worker, 128 requests without an answer, 128
  ports with 256 waiting messages, and 1024 UTF-16 units of name.

Interrupt checks cannot guarantee a heap ceiling or interrupt every native operation. These
budgets do not replace the renderer sandbox required by D12.

## Script admission

1. Require an active owner allowed to run scripts. Reject an unknown type or credentials mode
   before reserving work.
2. For each enforced CSP take the first directive present in `worker-src`, `child-src`,
   `script-src`, `default-src`. An empty directive denies. A `blob:` URL needs an explicit `blob:`
   source in each applicable list: neither a wildcard nor `'self'` grants access. Report-only
   policies cannot grant access.
   The worker inherits the creator's policies; the policy in a worker script's own response is not
   read (a gap: a site that restricts its worker with a policy of its own gets the page's instead).
3. A network script is requested with mode `same-origin`, so a URL or a redirect of another origin
   fails. `importScripts` uses `no-cors` under the script directives and may cross origins. Both use
   the script destination, need a successful status and a JavaScript MIME type, and their bytes go
   to the worker's parser only: the page's script never sees such a response.
4. A `blob:` URL is resolved at startup through the creator's exact `BlobStore` using the recorded
   origin. Never derive authority from the embedded URL text. Check the source budget before decoding
   or compiling; the type may be any, HTML asks for a JavaScript one only over HTTP. Revocation
   before startup prevents execution. After a successful load the source is independent of its URL.
5. A revoked, forged, foreign or blocked URL produces one asynchronous error at a live owner. Do not
   expose source text or distinguish what failed. Terminated owners receive nothing.
6. `eval` is off if the creator's policy disallows it or requires Trusted Types. In the latter case
   `importScripts` throws too, since a worker cannot make a `TrustedScriptURL`.

## Acceptance checks

`crates/lodestone/tests/script_workers.rs`, for module workers also: the graph with a cycle and
CORS, `blob:` and redirected modules, each way a graph can fail, CSP, credentials, early messages
around a top-level `await`, `import()` in a classic worker, the bounds, and termination while
graphs load. Use a script whose first statement posts a sentinel.
Require zero sentinels and one error for every denied startup, including another document's
same-origin URL, a forged origin or UUID, revocation in the creating task, unsupported MIME,
opaque creators, a foreign network URL and each blocked CSP fallback. Check multiple policies,
policy tightening before startup, permitted explicit schemes, disabled eval, and the absence of
page globals. Test FIFO delivery, independent globals, clone errors, queue and source limits at the
boundary and one byte over, starvation, deadlines, panic containment, termination during startup
and while `importScripts` waits, requests under the page's policy, ports in both directions, and
stale replies after frame replacement. Verify reservation recovery after each failure.
