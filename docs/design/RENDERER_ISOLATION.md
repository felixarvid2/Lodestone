# Isolated rendering in lode-shell

D12, phase F. Linux x86-64 and AArch64. This is an experimental test host.
Use controlled pages. The default shell, WebDriver and embedders continue
to run in one process. Scripting and network access each require a separate flag.

```sh
cargo run -p lode-shell -- --isolated --events --png page.png example.html
cargo run -p lode-shell -- --isolated --window --allow-network --enable-javascript https://example.org/
```

## Trust and data flow

- The parent owns the native window, input, output paths, navigation and child
  handles. For a local document it reads only the named regular file, sends
  UTF-8 bytes under a synthetic file URL and retains the bytes for reload.
  The renderer has no file loader or directory capability.
- The renderer owns the View, script contexts, layout and CPU raster. It
  starts with an empty environment, two private pipes and discarded stderr.
  It installs the sandbox before starting the View thread or accepting data.
  A failed handshake or mandatory filter fails the load. There is no retry
  in single-process mode.
- For HTTP(S) the parent also starts a trusted network service with one
  origin. The renderer never gets its pipe. The parent and service independently
  parse each request, check scheme, credentials, origin tuple and the core
  URL policy. This includes redirect hops and requests marked as documents.
  The service constructs fresh GET requests. It has no cookie jar or web
  cache, forwards no renderer-supplied headers, and drops Set-Cookie.
  Core CSP, CORS, mixed-content, integrity and frame checks still run within
  the engine. A compromised renderer can issue same-origin GET requests and
  see their responses. Document policies inside that process cannot protect
  against its compromise. The network process itself is outside the sandbox.
- The process boundary uses **scheme, host and effective port**. Cross-origin
  network frames, subresources and redirect hops are refused. Local data and
  inline frames use the engine's existing rules. Only a link offered during
  primary release or Enter can request a new top-level origin. The parent
  validates the URL and requires network opt-in, reaps the old children,
  then starts a fresh pair. It sends no old document, history, storage or
  script state. Link destination and page title remain untrusted. A gesture
  does not authenticate which link was under the pointer.

## Linux restrictions

The renderer sets no-new-privileges and disables dumpability. A mandatory
seccomp allowlist applies to all threads. The default result is ENOSYS.
Only standard input can be read, and only standard output and discarded
stderr written. No paths, sockets, fd transfer, exec, process creation or
executable mappings are allowed. The filter permits private anonymous mmap,
non-executable mprotect, thread creation with the glibc pthread flags, and
the memory, signal, time and synchronization calls in `lode-sandbox`.
A Landlock ruleset with no grants also restricts filesystem and TCP access
where supported (up to ABI 6). `--events` reports its availability. The
syscall filter applies even when the kernel lacks Landlock.

## Limits and failure handling

- Address space up to 2 GiB including the 256 MiB View stack, 32 file
  descriptors, zero-sized core and regular-file writes. Lower host limits stay.
- IPC v1 begins with `LD 00 01` and two little-endian u32 lengths. Typed
  JSON metadata is at most 64 KiB. URLs are at most 8192 bytes. A local
  document or response is at most 16 MiB, with up to 256 response headers.
  Frames must exactly match their declared RGBA size, at most 16,777,216
  pixels (64 MiB), 1 to 16384 pixels per side, scale 0.1 to 10. Only the
  parent encodes PNG. The parent checks dimensions against the requested
  viewport, allowing extra height only for full-page output.
- One outstanding exchange per child, 1024 fetch requests per renderer,
  10 seconds for a handshake, 30 seconds for a command including nested
  fetches. The window queues up to 64 commands and one pending bitmap.
  Saturated input may be dropped. The View channel holds one command and
  the reply channel up to eight messages. The parent clamps scheduled
  wakeups to 1–60000 ms and polls remote loads at least every 50 ms when
  idle. The window uses a 16 ms minimum timer interval.
- An update carries at most 256 title characters. The renderer stops adding
  diagnostics after reaching 4096 bytes, with up to 1024 characters per line.
  The parent strips control characters from displayed strings.
- EOF, broken pipes or timeout cause at most one automatic restart per
  session until a new origin is selected. Reopen the last accepted GET URL
  or immutable local document. Never replay the interrupted input. A second
  failure stops the session. F5 explicitly starts new children.

## Remaining work

Cross-origin subframes would need independent renderers, composition, input
routing and origin-checked messaging. This mode blocks them today. GPU
presentation, cross-process history, system fonts, authenticated requests,
POST, benchmarking and non-Linux sandboxes are outside this mode. This is
not clearance for general browsing or for enabling scripts in Ferrite.
Further review must cover service compromise, CPU and task exhaustion,
trusted navigation UI and the effects of automatic GET retries.

## Reproduce

```sh
cargo test -p lode-ipc -p lode-sandbox -p lode-shell
cargo run --release -p lode-fuzz -- ipc --iterations 20000 --seed 1
(cd fuzz && cargo +nightly fuzz run ipc -- -max_total_time=60)
```

Integration tests use loopback listeners, real renderer and service processes,
a Linux pidfd for the crash test and the same broker as the window. No display
server is required.
