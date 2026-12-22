# Dedicated workers

Part 18 implements classic dedicated workers for document-owned blob URLs.
Scripting must be enabled. The page binding installs lazily. It supports
`new Worker(url)`, the default options, message and error handlers, listeners,
`postMessage(value)` and `terminate()`. Unsupported options throw
synchronously. A worker for a URL that is not `blob:` gets an `error` event, like one whose script
cannot be loaded, and nothing is fetched.

## Owner and lifetime

Each document context owns a private table of monotonically numbered routes.
The route itself identifies the document generation. A fresh document cannot
look up an old pipe. The view and its frames share counters on their wake hub.
One sleeping thread per admitted worker runs a new Boa event loop with its own
microtask queue. No network thread waits for worker scripts. The host rotates
through the document's routes, taking one startup or reply at a time. Busy
workers schedule a 5 ms pump fallback, and a response wakes the view directly.
Worker startup, execution and messaging never hold page or iframe load open.
`View::pending_subresources()` includes active worker queues so an embedder
can drain finite work. For a page that keeps exchanging messages, use the
`LoadFinished` event to observe load completion and pump on wakeups.

The worker global provides `self`, the creator's serialized `origin`, message
listeners, `onmessage`, `postMessage`, `close` and microtasks. There is no DOM,
page storage, network host, timer service, nested worker or module resolver.
An uncaught worker failure ends that worker and delivers a generic error.
Termination and document teardown invalidate the route and discard its queues
without joining a thread. Closing from the worker preserves already posted
replies. The worker releases its reservation after dropping the context,
including on an unwind. A failed startup returns its reservation as well.

## Limits

- Four live workers per view across frames, including starting and stopping
  workers. Each executor requests a 64 MiB stack. Up to 1024 message listeners
  per worker. The URL uses the existing 16 KiB URL bound.
- 1 MiB UTF-8 source, checked before decoding. Each turn, including its
  microtasks, uses the tighter of the creator's limits and the defaults of
  `lode_js::Limits` with a finite deadline capped at one second.
- 64 queued messages and 1 MiB of clone data across the entire view in both
  directions combined. The sender reserves space before following getters
  and returns unused space immediately. Delivery, cancellation and errors
  return the charge. The existing clone graph limits are 64 KiB per message,
  2048 entries and 64 levels. The graph contains owned data and indices.
  BigInts cross as hexadecimal digits. Transfer lists and shared memory
  are unsupported.

Boa's interrupt checks cannot guarantee a heap ceiling or interrupt every native
operation. These budgets do not replace the renderer sandbox required by D12.

## Script admission

1. Require an active owner allowed to run scripts. Reject unsupported types and
   options before reserving work. Start with blob URLs only. A network-backed
   worker needs a separate reviewed fetch destination with redirect, origin and
   response checks.
2. For each enforced CSP take the first directive present in `worker-src`,
   `child-src`, `script-src`, `default-src`. An empty directive denies. Require
   an explicit `blob:` source in each applicable list. Neither a wildcard nor
   self grants access. Report-only policies cannot grant access. Recheck at
   startup and inherit the creator's policies without dropping earlier constraints.
3. At startup resolve through the creator's exact `BlobStore` using the recorded
   origin. Never derive authority from the embedded URL text. Opaque origins
   stay opaque and cannot create store entries under current policy. Check the
   JavaScript MIME type and the source budget before decoding or compiling.
   Revocation before startup prevents execution. After a successful load the
   source is independent of its URL.
4. A revoked, forged or foreign URL produces one asynchronous error at a live
   owner. Do not expose source text or distinguish which lookup failed. Terminated
   owners receive nothing.

## Acceptance checks

Use a script whose first statement posts a sentinel. Require zero sentinels and
one error for every denied startup, including another document's same-origin URL,
a forged origin or UUID, revocation in the creating task, unsupported MIME,
opaque creators and each blocked CSP fallback. Check multiple policies, policy
tightening before startup, permitted explicit schemes, disabled eval, and the
absence of page globals. Test FIFO delivery, independent globals, clone errors,
queue and source limits at the boundary and one byte over, starvation, deadlines,
panic containment, termination during startup, and stale replies after frame
replacement. Verify reservation recovery after each failure.
