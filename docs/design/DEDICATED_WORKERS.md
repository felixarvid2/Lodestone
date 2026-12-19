# Dedicated workers

Design for part 18. No worker constructor or new permission is enabled by this document.

## Owner and lifetime

Start with classic dedicated workers and a single owner document. A view keeps a
bounded queue of tasks identified by document generation and worker id. The owner
reserves a slot before scheduling startup. A new document never inherits a used id
with a live route. Queued work holds no reference to a view, DOM node or JS object.
The host checks both ids on dispatch and again on delivery.

Create a fresh JS context on its owning thread with a private job queue. Install a
small worker global with messaging, close and event handling. Do not install page
bindings, cookies, navigation, storage, fetch, dynamic imports, importScripts or
nested workers. Disable string compilation if the inherited policy blocks eval.
Pass only validated owned clone data between contexts. Reject transfer lists,
unsupported values and shared memory before enqueueing. Do not call into a page
while holding the message queue or the blob store lock.

Termination marks the route dead synchronously. Discard its pending work, wake
the executor and release its reservation once the context has been dropped.
A worker calling close may finish its current turn. On navigation, frame removal,
context poisoning or view destruction invalidate all affected routes, including
pending startups. Never wait for page code to cooperate with teardown on the UI
thread. A worker panic poisons that worker and drops its queue.

## Proposed limits

Count starting and stopping workers as live. Allow at most four per view across
all frames. Apply the tighter of the creator's script limits and the defaults of
`lode_js::Limits` to parsing and every turn, including drained jobs. Require a
finite deadline of at most one second. A view rotates through ready workers,
one task per worker per round. Bound source bytes at 1 MiB per worker, with the
document blob store's own quotas still enforced. Allow 64 queued messages and
1 MiB of serialized messages in aggregate per view, both directions combined.
Charge by encoded size before copying or allocating an input buffer. Release
the charge on delivery, cancellation or failure. Reject overflow without
evicting existing messages. Bound clone traversal by the existing node, depth
and byte limits even for cycles and repeated references.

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
