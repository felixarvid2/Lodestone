# Isolated rendering in lode-shell

D12, phase F. Linux x86-64 and AArch64. This is an experimental test host.
Use controlled pages. The default shell, WebDriver and embedders continue
to run in one process. Scripting and network access each require a separate flag.

```sh
cargo run -p lode-shell -- --isolated --events --png page.png example.html
cargo run -p lode-shell -- --isolated --window --allow-network --enable-javascript https://example.org/
cargo run -p lode-shell -- --isolated --remote-frames --allow-network --gpu --window https://example.org/
```

`--mcp` lets an AI agent drive the isolated window over stdin and stdout, see [MCP](../MCP.md).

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
  The service builds each request itself. It keeps no state and has no web cache.
  See [requests and cookies](#requests-and-cookies).
  Core CSP, CORS, mixed-content, integrity and frame checks still run within
  the engine. A compromised renderer can issue same-origin requests, with that
  origin's cookies, and see their responses. It can also read what any public server
  gives to a GET without cookies, see [other origins](#subresources-and-redirects-of-other-origins). Document policies inside that process cannot protect
  against its compromise. The network process has no syscall
  allowlist: it is only kept from programs, local sockets, other processes and, with Landlock, the
  user's files.
- The process boundary uses **scheme, host and effective port**. By default
  each renderer refuses cross-origin network frames. Local data and
  inline frames use the engine's existing rules. The renderer can request
  a new top-level origin only by offering a link during primary release
  or Enter, or when its own server redirects the page there. The parent
  validates the URL and requires network opt-in, reaps the old children,
  then starts a fresh pair. It sends no old document, history, storage or
  script state. Link destination and page title remain untrusted. A gesture
  does not authenticate which link was under the pointer.

## System fonts in isolated Linux processes

Without `--system-fonts` the broker does no font discovery. With the flag,
before opening a page, it takes one snapshot under `/usr/share/fonts`.
It considers at most 4096 entries down to six levels. The directories and
files must be root-owned and public, with no group or other write bits.
The broker skips links, non-regular files and private directories. It takes
only TTF, OTF, TTC or OTC files with a matching font signature. It prioritizes
the usual families in all their faces, then emoji, one font with Chinese,
Japanese and Korean, other common scripts and files with wide coverage, going
by file names alone, and then the smallest regular faces. It reads
at most 48 MiB in total, including rejected reads, and sends up to 64 files.
The snapshot is fixed for the lifetime of the window, across tabs, reloads
and delegated renderers. Fonts installed by individual users are excluded.

After the sandbox handshake and before Open the broker can send one
FontSet packet and wait up to five seconds for FontsReceived. The length
list must be nonempty and sum exactly to the payload size. Paths, names
of files and handles do not cross the pipe. A renderer cannot request
more data. Inside the sandbox, the engine registers up to 64 faces in a
memory-only collection. TTC faces count individually. The same bytes back
named matches and character fallback. The renderer never needs a filesystem
exception. If discovery finds nothing, the host warns and uses the bundled
faces. Even this limited set can be observed through text metrics, so
enable it only when needed. Each renderer can hold its own copy.

The isolated process test `isolated_named_fonts_use_only_the_supplied_snapshot`
uses a repository fixture for pixel comparisons. Run a local page with
`--isolated --system-fonts --events --png output.png` to see the file count
and byte total selected on a specific machine.

## Downloads in isolated Linux windows

Choose an existing folder on the host when starting the window.

```sh
lode-shell --isolated --window --allow-network --download-dir "$HOME/Downloads" https://example.org/
```

By default downloads stay off. With this flag, activate a top-level
same-origin download link or attachment with a primary click or Enter.
A separate host window shows the origin, byte count, proposed name and
folder. The origin and filename wrap at 56 characters. If they need
more than eight lines together the host refuses the prompt. Click Save
to confirm that file. Enter does not accept. Cancel,
Escape or closing an unconfirmed dialog discards the offer. A tab switch,
address change or renderer restart also dismisses it. Already confirmed
writes finish independently. There is at most one prompt and one writer
per window. The user must check downloaded files before opening them.

The broker considers only an HTTP 200 document response returned by the
existing network service within five seconds of activation. Each tab
can retain one candidate (at most 16 MiB). A matching DownloadRequested
event must contain exactly the final response URL, which the broker also
checks against the top-level origin and the URL policy. A renderer can
lie about the event and proposed filename. It cannot provide file contents,
select a path, confirm the prompt or observe the save result. Saving
does not repeat the GET. Only a GET response can be saved. Redirect checks, the request
limit and frame restrictions remain in force.
Automatic, embedded, data URL and headless downloads are outside this mode.

Names have the prefix `lodestone-`, up to 64 ASCII letters, digits,
underscores, dots or hyphens, and the suffix `.download`. The host pins
the folder at startup. It uses Linux /proc/self/fd and exclusive creation
with mode 0600. It neither overwrites nor launches files. A write failure
can leave a partial .download file. Run
`python3 shell/tests/isolated_downloads.py target/release/lode-shell` with
the X11 test tools to verify cancellation, confirmation, no second fetch
and no overwrite against a loopback fixture.

## Tabs in isolated windows

Ctrl+T or the plus button opens a new tab with a built-in local start page.
Use Ctrl+L for a URL or Ctrl+K for a web search. Opening a tab makes no
network request. Click a tab, use Ctrl+Tab or Ctrl+Shift+Tab to cycle, or
use Ctrl+1 through Ctrl+4 to select by number and Ctrl+9 for the last tab.
Ctrl+W, the close button and middle-click close a tab. Closing the last
tab exits. At narrow widths some buttons disappear. The shortcuts still
work in the main window.

Each tab has a separate broker thread, renderer, history, zoom, input
queue and frame mailbox, even when two tabs have the same origin. Each
web tab also has its own origin-locked network service. The window caps
the number of tabs at four, including closing workers until their children
have exited. The per-tab process, frame and command limits below apply
independently. A slow request in one tab does not block dispatch to another.
Closing discards queued input. An exchange that has already started can
run to its deadline. Window shutdown waits for child cleanup.

The parent paints the tab strip above the page in a separate non-scripted
View. The strip takes 42 logical pixels at a host scale clamped to 1–3.
The combined output stays within the 16,777,216 pixel budget. At the
limit, the strip takes space from the page. Labels contain up to 48
characters of untrusted plain text. Page zoom does
not change control placement. Page input excludes the strip. Switching
clears the previously displayed bitmap and closes the location and find
dialogs. Background tabs continue running with at least 250 ms between
timer polls and skip frame requests until selected. Script-created tabs
and sharing state between tabs are outside this mode.

A failed top-level renderer or broker exchange stops only that tab. The
first failure replaces the page with a host-rendered notice. Reload with
the button, F5 or Ctrl+R, enter another URL with Ctrl+L, or close with
Ctrl+W. The broker drops the renderer, network service and delegated
children. It keeps the original local bytes or most recent validated GET
address, the bounded history and zoom. Each notice has its own generation.
The stopped broker discards input, automatic ticks and earlier reloads,
and waits for a new host decision. Reload starts a fresh sandbox at the
current window size. Script state and unsaved form data are lost.

The Linux test `isolated_tabs_keep_separate_renderers_and_live_history_on_the_same_origin`
checks simultaneous scripted sessions. For the actual window, run
`python3 shell/tests/isolated_tabs.py target/release/lode-shell` after a
release build. This uses Xvfb, xauth and xdotool on a private display.
It checks live renderer PIDs, switching, input offsets and cleanup offline.
On Linux with Python 3.9+ and pidfds it also terminates one of two renderers
repeatedly and checks the notice, all three reload controls, closing from
the notice and retained state in the other tab.

## Input latency

In foreground tabs without remote frames, the broker may process up to
eight already queued inputs before asking for another bitmap. It batches
mouse moves, text and non-Enter keys separately from runs of wheel inputs.
Each line or pixel wheel is sent individually in order, including its
coordinates and both deltas. The renderer pumps after each message, so
a script can still cancel any one of them. A click, leave, Enter, host
command or change of renderer ends the run. After eight milliseconds the
broker stops taking extra events. An exchange in progress still has its
ordinary deadline. Remote frame hit testing still gets an intermediate
composition for every delivered event.

Run `python3 shell/tests/isolated_wheel.py target/release/lode-shell`
on Linux with procfs and the X11 tools above. A local page cancels every
fourth wheel. The next key reports how many events arrived and how far the
page moved. The test checks both directions. It reports all host reads and
elapsed time for each burst through the title change. These numbers include
X11 overhead and are diagnostic, not the live-site input percentile.

The renderer reports a quiet pump when the View needs no frame and
emitted no events. Only a timer poll on an unchanged tab, whose frames in
other processes are unchanged too, may skip the bitmap transfer. The host
still processes replies and timers. A missing hint requests normal painting.
A tab is polled when its next timer is due and at least once a second.
Every 50 ms is only for a renderer that says that something it waits for
runs on its own: a request, a worker or a WebSocket.
After something came it looks sooner, first 1 ms later and then each time
after twice as long. An answer or an event from a network service ends the
host's wait at once, but a tab that paints keeps to 60 polls a second and
one in the background to its 250 ms.
The window also skips another presentation of identical pixels if
the tab controls and address are unchanged. Resize and system redraw
requests still repaint.

`python3 shell/tests/isolated_input.py target/release/lode-shell` measures
100 key presses after 160 mouse moves each on a scripted local page at
1280 × 800. It uses the X11 tools above, reports median, p95 and maximum
time from the key command to an observable native title change, and fails
if p95 exceeds 200 ms or the title does not update within three seconds.
The test includes X11 command and scheduling overhead. It is an offline
regression check. Live-site tasks require separate measurements.

Run `python3 shell/tests/isolated_navigation.py target/release/lode-shell`
on Linux with procfs and the same X11 tools. It counts host reads over
one idle second, checks that they total less than one full bitmap,
then exercises location, search cancellation, two loopback origins,
back, forward, reload, zoom, find and keyboard isolation. No search
query is submitted.

### Repeated navigation in a single window

On Linux with the X11 tools above, procfs and procps, run:

```sh
python3 -B shell/tests/isolated_stability.py target/release/lode-shell --output stability.csv
```

The test uses a private X server and two temporary loopback HTTP origins.
Its default 150 cross-origin link clicks exceed the history bound of
128. Every tenth page opens a second tab, switches between tabs, checks
script state and closes it. Once there is history, the test also goes
back and forward. It checks the request sequence, replacement of renderer
and network processes, sandbox startup and final cleanup. The browser
must answer each observed action within five seconds and the p95 time
from key to title update must be at most 200 ms.

Use a new output file per run. Each row records click-to-title time,
key-to-title times, resident memory by process and the host's open file
descriptor count. Times include X11 and scheduling overhead. The memory
samples describe a settled page before the click and are not peak RSS.
Use `--cpu` for the CPU presenter or read the printed adapter for the
default path. The test accepts 1–10000 clicks (`--pages`) and 0–60 seconds
per page (`--dwell`). With at least one second of dwell, a key also checks
that the page's periodic timer has changed the DOM. These observations
cannot establish responsiveness between actions or replace the live tests.

### Native Wayland verification

Run the following as a non-root Linux user with Sway (including swaymsg),
wtype and wl-clipboard on PATH. The test creates a private headless seat
with Xwayland disabled, its own runtime directory and clipboard. No desktop
session needs to be running.

```sh
python3 shell/tests/isolated_wayland.py target/release/lode-shell
python3 shell/tests/isolated_wayland.py target/release/lode-shell --cpu
```

The test drives the location dialog, two loopback origins, back and
forward, reload, zoom, both find directions and a second tab. A separate
local document checks a native paste event and Unicode copy. Sway moves
focus between the page and the open find window. The first run allows
normal CPU fallback. Check both `isolated GPU` lines and any fallback
messages in the log before recording GPU coverage. The second run forces
CPU presentation. These checks cover behavior, not display timing.

## Clipboard in isolated windows

In a focused Linux page, Ctrl+C and Ctrl+V copy and paste plain UTF-8
text. Install `xclip` for X11 or `wl-clipboard` (wl-copy and wl-paste)
for Wayland on an absolute PATH. The parent spawns the helper directly,
passes text through pipes and keeps a copy owner until replacement or
exit. A desktop clipboard manager can retain the text after exit. Missing
helpers and failed reads leave the page alone. On Wayland use a compositor
with data-control support (tested with Sway). Where wl-paste must open
a surface that takes keyboard focus, the read is discarded (Weston).

Only a native non-repeating shortcut on a displayed tab starts a gesture.
The broker checks its renderer ID, address, focus generation and two-second
expiry before and after the request. Switching tabs, losing window focus or
exiting cancels outstanding reads. The helper has one second for pipe I/O.
Each transfer is at most 512 KiB with no NUL. The parent accepts a nonempty
Update payload only as the answer to Copy. Paste is delivered to the same
broker-selected focused frame chain as keyboard input, including a focused
cross-origin field. The page can read or cancel a paste event and can supply
custom copy data. Default field copy excludes passwords. The OS bridge
grants no script clipboard permission. Background pages, headless output
and diagnostic events cannot start a transfer.

Run `python3 shell/tests/isolated_clipboard.py target/release/lode-shell`
with the same X11 test tools as the tab test and xclip. It uses a private
X server, checks Unicode in both directions, delayed reads on a tab switch,
passwords and script-generated events. The process tests in `isolated.rs`
cover cancellation and frames without a desktop.

## Location and history in isolated windows

Ctrl+L opens a separate native location window. Its local View uses fixed
markup without scripts or a network loader. The broker supplies the current
validated web URL as an editable value. It leaves local file paths blank.
Type an HTTP(S) URL or a host (defaults to HTTPS) and press Enter or Go.
The host applies the existing URL, port and credential checks. Invalid
addresses never trigger a search.

Ctrl+K starts an empty DuckDuckGo search. Only Enter or Search submits the
query as a URL-encoded parameter over HTTPS. Both modes require
`--allow-network` for submission. Typing, switching modes and Escape send
nothing. Treat submitted searches as URLs visible to the destination,
session history and potentially `--events`. Input is limited to 8192
characters and both the trimmed input and final URL to 8192 UTF-8 bytes.

Use Alt+Left and Alt+Right, browser keys, mouse back/forward buttons or
the location window controls to traverse history. F5 or Ctrl+R reloads.
Within the live top View, traversal uses the engine's history, including
same-document state and popstate. Only the broker can switch between
processes. It tracks up to 128 observed top-level web URLs for the live
View and up to 128 entries per direction outside it. A renderer reports
an index strictly below its count. Neither number controls allocation.
Script changes between reports can be missing after a process switch.

After a switch or reload, the broker revalidates the target and starts
fresh children for a new GET or reuses the original immutable local bytes.
It never reopens a local file from a URL. It does not restore scroll or
script state from a discarded process or send its history to the next
renderer. New visits clear the forward branch. Failed web loads in the
top window use the engine's opaque error page so Back remains available.
Frame delegation restrictions still apply.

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
- 512 threads. The kernel holds a renderer to them through `RLIMIT_NPROC` in a user namespace of
  its own, or the broker counts them where that does not work ([L3](../M6_SECURITY_REVIEW.md)).
- IPC v12 begins with `LD 00 0C` and two little-endian u32 lengths. Typed
  JSON metadata is at most 64 KiB. URLs are at most 8192 bytes. A local
  document or response is at most 16 MiB, with up to 256 response headers.
  Frames must exactly match their declared RGBA size, at most 16,777,216
  pixels (64 MiB), 1 to 16384 pixels per side, scale 0.1 to 10. Only the
  parent encodes PNG. The parent checks dimensions against the requested
  viewport, allowing extra height only for full-page output. For PNG output,
  the parent polls pending top-view resources for up to five seconds by
  default. Explicit `--wait` takes precedence. The per-command deadline
  still applies to an exchange that has already started.
- Ctrl+= / Ctrl++ and Ctrl+- reflow the top document in steps of 1.1.
  Ctrl+0 resets zoom. The broker keeps zoom across a restart or navigation
  in this window. It accepts 0.25 to 5 with combined scale 0.25 to 8, the
  range a child viewport can reproduce. F9 and --readable only try a
  reflow from 100% when both presets fit. Only a response to this request
  may report a changed zoom of 110% or 150%. The broker requires child
  surfaces to use the combined scale and still enforces the limit
  per surface. Pointer coordinates and pixel deltas are converted in queue
  order. Line deltas remain in CSS units.
- The native find dialog owns its input. Only the top renderer receives
  a find command (at most 256 Unicode scalars, no control characters).
  It sees the query, so avoid sensitive input. The broker never forwards
  it to remote frames or replays it on renderer restart. A report contains
  only the one-based active index and count (0/0 if unmatched, at most
  1000), or no search. Direct selection accepts indices from 1 to 1000.
  Missing indices never wrap. The dialog uses its own non-scripted local View.
  The renderer cannot supply markup or request the dialog be opened.
- One outstanding exchange per child, 1024 fetch requests per renderer,
  10 seconds for a handshake, 30 seconds for a command including nested
  fetches. Each tab queues up to 64 commands and one pending bitmap.
  Consecutive pending pointer moves or consecutive resizes use one slot
  with the latest sample. Any intervening command ends the run. When
  saturated the queue can still replace the last matching sample. Other
  excess input may be dropped. The View channel holds one command and
  the reply channel up to eight messages. The parent clamps scheduled
  wakeups to 1–1000 ms. The window uses a 16 ms minimum timer interval.
- An update carries at most 256 title characters. The renderer stops adding
  diagnostics after reaching 4096 bytes, with up to 1024 characters per line.
  The parent strips control characters from displayed strings.
- An expired request is never written to the child. After a read timeout or
  broken IPC channel the broker retires the sender and kills the child.
  A late response cannot be mistaken for an answer to a later command.
- Only headless captures automatically retry EOF, broken pipe or timeout,
  at most once until navigation. They reopen the last accepted GET URL or
  immutable local document and never replay interrupted input. Interactive
  windows use the error page above.

## Direct cross-origin frames

`--remote-frames` requires both `--isolated` and `--allow-network`. The top
HTTP(S) page and a delegated document can each delegate a direct cross-origin
iframe src. Children of the document's own origin stay local. An intervening
local frame cannot delegate. Sandboxed and opaque owners cannot delegate.
A sandboxed remote child can still run as a leaf. The owner checks frame-src before offering a slot. The
broker checks the scheme, credentials, origin difference and core frame
policy, including mixed content. It starts another sandbox and a fresh GET
service locked to the target origin. No response bytes or child pixels go
back to the embedding renderer.

The child shell generates an inert container at the parent origin with
the escaped iframe URL and sandbox attribute. The broker supplies up to
three earlier origins from its own admitted tree. The child checks canonical
HTTP(S) origins and includes them before the immediate parent in the loader's
ancestor list. It receives no parent page, path, query or cookie data.
The ordinary frame loader applies X-Frame-Options,
frame-ancestors and iframe sandbox restrictions. Redirects, links, scripts and
forms lead the frame within the child's locked HTTP(S) origin. The child loader
checks form-action, sandbox and ancestor constraints. A replacement must commit
in the wrapper's sole current slot and gets a new mailbox. To another origin the
frame goes with [a new renderer](#a-frame-that-goes-on-to-another-origin). The broker
retires removed slots and rejects changes of URL or sandbox under a live ID.
A failed child leaves an empty slot. It does not get an automatic restart.

A frame without a place on the page (`display: none`, no width or height, a transform to
nothing) runs too, as in browsers: silent logins and the first check of a card payment are such
frames. Its viewport is one device pixel, since a bitmap cannot be empty. It is never drawn and gets no
input. It keeps its document when the page shows or hides it. Those that are seen come first, and of the
others one document may start four, so they cannot take all eight slots.

- Up to eight simultaneous slots and 48 start attempts across the whole tree
  per top renderer including failures. Depth is also capped at four delegated
  edges. A child cannot obtain a fresh budget by requesting grandchildren.
  Each has at most 4,194,304 pixels (16 MiB, a full page of 2560 x 1600), and a taller one
  is cut off at the bottom. Coordinates are
  within ±1,000,000 device pixels, the parent scale and at most 512 bytes
  of sandbox tokens. The ordinary URL, IPC and per-process limits also apply.
  Commands are sequential, so delays and resource use add up across children.
- The broker compares a white placeholder against a black paint pass per
  slot and copies pixels only where both colours match exactly. It routes
  pointer and wheel input through the same destination mask (one byte per
  parent pixel per slot, at most 16 MiB per slot). Both sampling and input
  invert the same 2D affine matrix at device pixel centres. The translation
  rounds to device pixels. Linear coefficients are finite with magnitude at
  most 10⁷ and the determinant has magnitude at least 10⁻¹⁰. Inert and
  `pointer-events:none` slots receive no pointer input.
- A press selects a path of iframe owners. Tab and Shift-Tab traverse local
  tab orders and continue at process boundaries without replaying keydown.
  The broker refreshes coverage after a Tab scroll and rechecks the focus
  path on each synchronization. A parent script changing focus blurs the
  previous child immediately and preserves the new local DOM focus. Typing
  remains blocked until a physical press or Tab reestablishes the route.
  Empty slots are skipped with at most one wrap per owner. Leaving a path
  clears its focus. A removed, inert, failed or fully covered destination
  loses keyboard routing until another press or Tab. Only the broker routes
  user input. A message from a document cannot select a sibling process.
- Mouse capture follows the primary press through the nested broker route.
  A boolean query goes only to that route. Moves and release may then leave
  the iframe bounds, using the original inverse transform. An inert, removed,
  pointer-transparent or fully covered slot loses delivery. Physical release
  ends routing even if the child still claims capture.
- Direct parent/child postMessage checks the requested target origin before
  export. The receiver derives event.source and event.origin from its own
  window registration. Opaque frames require a wildcard and report "null".
  The broker pairs pipes by slot. A remote message carries no origin, window
  handle or graph index. Delivery follows the pump and can be delayed.
- A message is a structured clone, written as the JSON text of its graph:
  Map, Set, Date, RegExp, BigInt, errors, buffers and their views, holes,
  repeated references and cycles arrive as they were. Blobs do
  not cross, and a message that holds one is dropped. The text comes from
  another renderer, so the receiver takes only a graph that a page could
  have made: indices within the nodes, and for each kind the fields that
  the codec writes. Other text is skipped.
- A `MessagePort` crosses with a message. The side that sends it keeps it as a port of the
  proxy window, and the other side makes a new pair with one end there, so a port can go on to a
  third process and messages follow it. A line of mail names a port by the number that its first side
  gave it, and only ports that crossed the same proxy can be named: a compromised renderer reaches
  no other port. A proxy holds at most 32, all windows of a renderer 128 together. When a port has nobody
  left, the other side is told and forgets it, and a frame that goes to another origin loses all.
- Each document that has loaded in the slot fires the iframe's `load` event once.
- A message is at most 1 MiB of text. The payload of a packet carries the
  mail, one message per line, at most 256 messages and 4 MiB in each
  direction per exchange. The rest waits for the next exchange, up to 1024
  messages and 8 MiB for each frame. More are dropped.

### A frame that goes on to another origin

A payment goes from the shop's provider to the buyer's bank and back, a login by way of another host.
A frame does that by a redirect, a link, a script, a refresh or a form (D27). Its renderer never
asks for the address. It ends the load and names the address to the parent, with the body of a form.
The parent then:

1. checks the address as for a link of the old origin and as for a frame of the owner (scheme,
   credentials, mixed content), and the type of a form's body as for a page that leaves;
2. counts a start against the 48 of the page, so two servers that send a frame back and forth end;
3. ends the old renderer with its services, sockets, storage and the frames inside it;
4. tells the owner's renderer the new origin (`Move`), and goes on only if the CSP of the owner lets
   a redirect lead there. The owner first gets what the old document wrote before it left. It does not learn the address. Its messages to the old document that
   still wait are dropped, and from here `event.origin` and `targetOrigin` mean the new origin;
5. starts a renderer and services for the new origin, with the same sandbox flags and ancestors.
   `X-Frame-Options` and `frame-ancestors` of the new page apply.

The parent writes who led there: `Referer` and `Origin` hold the old origin at most, a sandboxed frame
stays opaque, and the first request has no cookies when another site led to it, also by way of a
redirect. A frame of a public page still reaches no private address through any of the pages it was
at. A 307 or 308 that wants the body of a form at yet another origin is refused, as for a page. The
way may lead back to the owner's own origin. That page runs apart from the owner, which reaches it by
messages but not through `contentDocument`.

A refused address leaves the slot empty.

The owner sends its frame to another origin in the same way as by `src`: with `contentWindow.location`,
with a link or form that has the frame as its `target`, or by a redirect of its own server. The slot
gets a new number, so the parent ends the old child and starts one at the new address. The body of
a form comes with a message of its own (`TakeForm`) and has the types and size of any form. `Origin`
and `Referer` are the owner's origin, or nothing if the Referrer Policy says so or a document of another
origin in the owner's process led there. `form-action` holds for the address of the form and for the
redirects within the owner's origin, not for those that come after.

### A frame that sends the tab elsewhere

The last step of a payment or a login is often a link, form or script in the frame with the target
`_top`, or `top.location` (D28). In the frame's renderer the inert page around it stands for the tab.
The renderer names the address to the parent, and it is the parent that decides:

1. A frame without a sandbox may do it if it has the origin of the page in the tab, or after a press or
   key that the parent itself sent into it since it came to its origin. No message of the renderer
   counts as one.
2. A frame with a sandbox needs `allow-top-navigation`, or `allow-top-navigation-by-user-activation`
   and such a press or key.
3. The address is checked as for a link of the frame's origin that leaves a page.

The tab then goes there as from a page of the frame's origin: that origin at most in `Referer` and
`Origin`, no `SameSite=Strict` cookies if the page is of another site than the frame, and the address
space the frame could reach. If the page leaves at the same time, the page's own way counts. The
page itself is not asked, as in other browsers; Back leads to it. `_parent` reaches only a tab that is
the frame's parent, never a frame in between.

## Presentation and security review

Isolated windows use wgpu by default. Pass `--cpu` for direct CPU display.
The parent starts a dedicated presentation thread. It creates the device,
converts the checked CPU bitmap to premultiplied tiles and clears old
scene state on replacement. One pending frame and its window dimensions
replace older pending work. One frame can be in flight and one allocation
is kept for reuse. The combined bitmap limit applies to each. Renderers
supply no GPU commands, handles, shaders or display lists.

The window keeps the latest page and host controls on the CPU. Adapter
or surface failure, lost devices and incomplete frames switch the same
window to CPU display without reloading the document or replaying input.
A skipped swapchain frame requests another redraw after 32 ms. Use
`--events` to see the selected adapter and any fallback. The offline tab
test exercises the default path, explicit CPU mode and an unavailable
backend. PNG output still uses CPU by default. An explicit `--gpu` PNG
capture requires successful readback.

The broker, services and GPU stack are trusted. A compromised top renderer
can request allowed frame origins with the extra opt-in, choose placement
and overlays, and send arbitrary data as its own origin. Geometry and load
signals are untrusted. A compromised child retains GET access to its network
origin even when script sees an opaque origin. Message contents are untrusted
even for a matching origin. This design does not prevent clickjacking, timing
channels, resource exhaustion or compromise of the trusted processes.

### Review of the nested boundary

The broker validates every target independently against the immediate origin.
An unsandboxed compromised child can request allowed descendants just as a
compromised parent can. It cannot provide the outer origin chain, expand
the shared process budget or open another slot through a broker-known
sandbox. CSP checks made in a compromised owner are not a broker guarantee.
A malicious renderer can lie about what is visible inside its own rectangle.
The masks restrict destination pixels at each boundary, not the meaning
of those pixels. Conservative clipping can leave edge pixels blank.

The Linux integration tests use separate loopback origins for relay, focus,
transformed input and rejection by an outer CSP ancestor. A listening
endpoint checks that no connection reaches a fifth level or a child of a
sandboxed host. IPC tests reject duplicate IDs, inconsistent focus, invalid
matrices and oversized ancestor chains. Both fuzz drivers exercise the v8
decoder and inverse mapping. These are engineering checks, not an external
sandbox audit.

## Requests and cookies

The page's own renderer can navigate with GET and POST and use `fetch()` with GET, HEAD, POST,
PUT, PATCH and DELETE, all to its own origin only. Images, styles, fonts and scripts are always
GET. A body is at most 16 MiB, as much as a `Blob` holds, so that a photo can be uploaded, and the
broker holds at most 64 MiB of bodies of one renderer's unfinished requests; a request over it is
refused. The renderer may name up to 64 request headers of 16 KiB together.
The parent and the service each refuse Fetch's forbidden names, `User-Agent`
and values with control characters. The service adds its own `User-Agent`, the framing and, on a
request with a body, `Origin` with the origin it is locked to. `Authorization` is a header like any other here, since the server
is the page's own; another origin's server has to name it in its answer to a preflight. A frame
of another origin may do the same as a page.

Requests run in parallel, as they do for other origins below. The renderer numbers them, the
parent answers at once that a request is queued, and the renderer polls for finished ones while
the page runs. The service makes eight at a time. At most 32 are outstanding per renderer, to all
origins together, and 1024 go to the page's own origin. A request for the page itself waits for
none of these places. A service that dies is started again, twice per renderer. One that is silent
for 20 s longer than a request may take is ended.

A request that the page aborts, or that belongs to a page that is gone, leaves its place at once
(`Cancel`). A GET stops. What was sent with another method goes on, as the server may have acted
on it, and the parent keeps its cookies. At most 64 such requests may be under way before new
ones are refused. The engine lets go of the old page's GETs before it loads the next page.

When a command has 10 s left of its 30, the renderer is refused whatever still waits, in the same
way. While the page itself is awaited it is 2 s instead, and a page that comes late gets up to 5 s
more for its scripts.

When the renderer ends because the tab goes to another origin, reloads or closes, the parent waits
in the background for requests with another method than GET, such as a logout, for at most 30 s,
and keeps their cookies. The service process lives that much longer. A renderer that leaves by a
link has 20 ms to hand over what the click sent.

The parent does its checks twice: the URL, the method, the headers and the `Cookie` header when a
request comes, and `Set-Cookie`, redirects to other origins and downloads when the answer comes.
Of several requests for the page itself only the answer to the last one can redirect the tab or
become a download.

The page itself (a GET that answers 200) also comes in parts, as `Beginning`: its headers and what
there is of the body, from the first KiB and each time that has doubled. The parent accepts it for
no other request, treats its cookies like those of an answer, and gives the renderer only that of
the last request for the page. The renderer then asks for what the page names while the rest is
on its way. `Fetched` still ends the request, with the whole body or none, and redirects and
downloads are decided there.

The parent owns one cookie jar per window (`CookieJar`, RFC 6265bis), shared by its tabs. It is in
memory unless `--cookie-file` keeps the persistent cookies. For each request the parent
picks the `Cookie` header and hands it to the service for that request alone. A header
from a renderer ends the load. The parent stores `Set-Cookie` and removes it from what the
renderer gets, so a renderer never sees an HttpOnly cookie. `document.cookie` and `cookieStore`
ask the parent, which answers for the locked origin only and applies the jar's rules: a script can
neither read nor replace an HttpOnly cookie.

Third-party cookies are blocked: a renderer for a frame of another site gets, sends and stores
none. One of the page's site has them when every frame between the two is of that site and none of
them is sandboxed (D25). When a link on another site opens a page, `SameSite=Strict` cookies are withheld until its
document has answered, redirects included, and again when that same address is reloaded.

## Subresources and redirects of other origins

Images, styles, fonts, scripts and `fetch()` may come from other origins, for the page and for a
frame of another origin. A script may also send a body, another method and headers of its
own with `fetch()`, once the server has allowed it. The parent starts one more service process for
them when the first is asked for (`--foreign-service`, up to three times per renderer after a
crash). So the answers of strangers are never parsed in the process that handles the page's
cookies.

- A `Foreign` message with a cookie from a renderer ends the load. The parent and the
  service each check that the target is a web URL of another origin, that the destination is a
  subresource and that the URL policy allows it, mixed content included. Files are fetched with
  GET or HEAD, and only `Accept` and `Accept-Language` pass, with values that need no CORS
  preflight.
- **Script requests with a body, another method or other headers.** The service makes the CORS
  preflight itself (`lode_net::preflight`, the code that `fetch()` uses outside the sandbox). It
  sends an `OPTIONS` request with the origin, the method and the names of the headers, and nothing
  else before that server has agreed. So a compromised renderer cannot skip it, as it could if it
  made the preflight and only reported the result. The rule is stricter than the web's: a simple
  POST and one in `no-cors` mode are asked about too, so a server that does not know CORS never
  gets one. Each redirect hop is asked about again. The body is at most 16 MiB. A request that needs cookies is allowed only by
  an answer that allows cookies, though none are sent. There is no preflight cache. An upload
  listener of `XMLHttpRequest` forces no preflight for a GET or HEAD here.
- **Cookies.** None is sent and none is stored, with one exception (D24): what the page's own script
  asks for with cookies (`credentials: 'include'`, `withCredentials`) at another origin of the page's
  site, such as `api.shop.example` from `www.shop.example`, and a WebSocket there. The parent adds the
  cookies, as for the page's own origin, and hands the request to a third service (`--kin-service`),
  which makes no others. So the servers of strangers are still answered in a process that never
  sees a cookie. That service makes the CORS check itself. Of an answer that the server does not let
  the page read only the cookies go on, to the jar. So even a compromised renderer cannot read it.
  Images, styles, fonts, scripts and frames of the same site still go without cookies. The renderer can ask for no `Origin`,
  `null` or its own, which the service writes. It cannot name another.
- **`Referer`.** Requests to the page's own origin, navigations within it too, name the document as its
  Referrer Policy says. The parent and the service each check that the address belongs to that
  origin and has no credentials and no fragment. Another origin gets the page's origin at most,
  whatever the policy says (`unsafe-url` as well), and nothing over `http` from an `https` page:
  the services take nothing else. What a style sheet of another origin asks for names nobody.
- **Who led to a page.** The page that a clicked link of another origin leads to, or that a redirect
  leads to from there, and a frame of another origin get the origin of the page before them or
  around them, in `Referer` and in `document.referrer`. The old renderer says only whether its
  Referrer Policy (or `rel=noreferrer`) allows that. The parent writes the origin, from the address
  it knows, and a renderer that sends one ends. It goes with the first document and its redirects,
  not with a reload. A redirect's own `Referrer-Policy` can stop it, and so does a request whose policy
  is `same-origin`.
- **The frame's name.** `window.name` in a frame of another origin is the iframe's `name`, as sites use it
  to pass settings. The parent hands on at most 4096 bytes; a longer one is left out.
- **`Sec-Fetch-Dest`.** The transport says `iframe` for the document of a frame, to `https` and
  loopback servers. Nothing else of Fetch Metadata is sent, and a page cannot set it.
- **Address spaces.** The service connects only to addresses the page may reach: a public page
  to public ones, a page at a private IP address also to private ones, and a page at `localhost`
  or a loopback address to all. The check is on the resolved address that the connection uses, so
  neither a DNS name nor a redirect gets around it. An intranet page with a name counts as public
  and cannot use other intranet hosts.
  The page's own host stays in the address space of its first answer (the widest one in it), so a
  name that later leads to this machine or the local network is refused (DNS rebinding). If its
  service has to be started again, a public page's gets public addresses only; an intranet page
  with a name must then be reloaded. Frames reach at most what the page that owns them reaches.
- A sandboxed document without `allow-same-origin` is a stranger to the page's own origin too (D29). All
  its subresources go this way, without cookies and with `Origin: null` or none. The service refuses
  a request to the page's own origin that names the page.
- The engine still applies CORS, CSP, integrity, `nosniff` and the opaque response rules. They
  protect a page from its own scripts, not from a compromised renderer: that one can read every
  public answer. Without cookies and private addresses this is what anyone can fetch, except for
  servers that trust the user's IP address.
- Eight requests run at a time, apart from the eight to the page's own origin. Each gets 10 s with its body, and a preflight 10 s of its own. An origin that let one time
  out is left alone for 30 s, except by `fetch()`. So silent hosts cannot end the page. One
  finished answer (at most 16 MiB) waits in the parent and one more per service is being read. The
  rest wait in the services.

When the server of the top-level page answers with a redirect to another origin, the parent reads
the target itself, refuses the answer to the renderer and opens the address as a fresh GET in new
processes. That keeps the target from the page's scripts, not from a compromised renderer, which
can ask for the same URL with `fetch()` and read `Location`. The URL must pass the same policy as
a link. As a redirect needs no click, the new page's service also connects only to addresses that
every page before it in the chain reaches: a public site cannot send the tab to a router or to
this machine. Intranet sites with names count as public, so their redirects to each other fail
when they lead to private addresses. 307 and 308 after a POST are refused, as they would send the form on. The new address
replaces the redirecting one in the history. `SameSite=Strict` cookies are withheld when the hop
crosses sites. A tab follows at most 20 such hops without a click or a new address. A
click whose redirects end in a file offers the download and returns to the page.

A page also leaves for another origin by script (`location`, `link.click()`), a refresh or a form
(D23). The renderer hands over the URL, whether the page may be named, whether the entry is replaced,
and what a form posts. It ends then, and the parent opens the address in new processes under
the rules of a redirect: the policy of a link, no narrower address space than the page's
own, 20 hops without a click (counted anew when a page was open for 10 s) and `SameSite` by
site. Only a link that the user clicks may lead to an address on the local network. What goes while
the page still loads, without a click, replaces its entry, so that the way back does not lead
straight on again.

A form's POST goes with the first request for the new page. The parent takes only the three types
that a form can send, writes `Origin` itself (the old page's, or `null` when its policy does not name
it) and sends only `SameSite=None` cookies to another site. The new renderer sees a GET of the address
and never the body. 307 and 308 within the new origin send the form on, no other answer does, and
neither a reload nor the way back sends it again.

A frame goes on to another origin [in its own way](#a-frame-that-goes-on-to-another-origin).

## WebSockets

The renderer sends `Open` with a URL and subprotocols, and the parent checks the URL
as it does for a fetch. A socket to the page's own origin runs in the service that is locked to it,
with the jar's cookies for that request. One to another origin of the page's site runs in the service
for those, with cookies too, and every other one in the service for strangers, without
cookies. Both keep to the page's address space. `Set-Cookie` in the answer goes to the jar, not from
strangers, and is removed before the renderer hears that the socket is open. The renderer cannot
name an `Origin`, and one that names cookies is ended.

The service makes the handshake, checks the frames and passes on whole messages, so the renderer
never holds a network socket. A renderer has at most 32 sockets, and 16 MiB waiting to be sent.
The service stops reading a socket when 1 MiB waits for the page, and goes on as the page reads. A
renderer that breaks one of these rules is ended. When it ends, so do its sockets.

## Remaining work

Perspective transforms, partial coverage and blending, touch capture,
cross-process restoration of script state, and Blobs in messages remain open. Script
cannot grant keyboard routing to a different process. GPU
presentation still rasterizes and combines frames on the CPU. Private fonts,
HTTP authentication, benchmarking and non-Linux sandboxes are
outside this mode. Further independent review is needed before general
browsing or enabling scripts in Ferrite.

## The agent host

With `--mcp` a thread of the parent reads JSON-RPC lines from stdin and hands each request to the
window's event loop, which calls the functions its own mouse and key events call. Two messages
exist for it: `Read` returns the visible text and controls as `Content` (JSON in the payload, at
most 8 MiB and 1,000 controls, checked by the parent), and `Reveal` scrolls to a control and returns
the point where a click reaches it. Only the top renderer answers them, and it learns no more from
them than that the page was read. The renderer is not trusted: a compromised one can lie about
what is visible, as it can in its pixels. In this mode an offered download does not need the window
to have the focus, since the agent's click is the gesture. Escape goes to the page in every isolated
window; Ctrl+Q quits.
