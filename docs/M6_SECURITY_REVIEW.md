# M6 security review: sandbox and broker IPC

The findings list of gate 6 of the [M6 exit test](M6_EXIT_TEST.md#6-security).

## The review

- 2026-12-22, by a separate AI review with its own brief that had not written the code. It read the
  source and ran one dynamic check; it changed nothing.
- Read in full: `lode-sandbox`, `lode-ipc`, `shell/src/isolation/` apart from parts of `address.rs`
  and `mcp.rs`, the cookie file, and the fetcher, resolver and address spaces of `lode-net`.
- Not covered: the insides of `ureq`, `rustls`, `ring`, `wgpu`, `winit` and the script engine; what
  the renderer checks about itself (CORS, CSP); AArch64 at run time; a kernel without Landlock; a
  real window session; fuzzing.
- Result: no way found for a compromised renderer to leave the sandbox, crash the broker, or get
  the data or HttpOnly cookies of another site. Three findings and three documented limits that
  the reviewer would not accept unchanged for a beta.

## Findings

| | Severity | Finding | Outcome |
| --- | --- | --- | --- |
| R1 | high | DNS rebinding: a public page's own-origin requests followed its name to a loopback or private address, with every method | **Fixed** |
| R2 | medium | A page could frame loopback and private addresses without a click, and learn from `load` whether they answer | **Fixed** |
| R3 | low to medium | The window showed only the page's title, never where the page is from | **Fixed** |

- **R1.** The first answer of the resolver for a page's host fixes the address space of the host
  (the widest in the answer) for the life of its network service. Later answers, for HTTP and
  WebSocket, may not be closer. A service that is started again for a public page is limited to
  public addresses, and history keeps the limit of an entry.
  Test: `a_pinned_host_never_moves_closer`. A replay with a name that changes from the machine's
  outer address to 127.0.0.1 gave the page the local server's answer before, and no request
  reached that server after.
- **R2.** A frame, and the frames in it, reach at most what the page that owns it may reach, as for
  a redirect. In the same replay the framed local server was asked before and not after.
- **R3.** The button for the address shows the host, from the broker's own address of the tab, with
  the scheme when it is not `https`. Of a long host the end shows. Windows narrower than 640
  logical pixels have no room for it and show "Address". Test:
  `the_strip_names_the_host_that_the_broker_knows`.

## Limits the reviewer named

| | Limit | Outcome |
| --- | --- | --- |
| L1 | The network services parse hostile data with all the rights of the user | **Reduced**: no new programs, no local sockets, no files of the user, no writes (below) |
| L2 | No public suffix list: a page under a suffix such as `com.sg` can share `Domain` cookies with unrelated sites | **Fixed**: the whole list is built in |
| L3 | A renderer may start threads without a limit and use up the user's process quota | **Fixed**: 512 threads at most |

- **L1.** Both services lock themselves down before they read anything
  (`lode_sandbox::confine_service`). seccomp, which is mandatory, denies `exec`, sockets other than
  internet and netlink ones, and calls that reach other processes. Landlock, where the kernel has
  it, allows only reads of `/etc`, `/usr`, the libraries and the resolver's files in `/run`. What is
  left: a compromised service can still connect to any address, and without Landlock it can read
  the user's files. Test: `a_network_service_has_the_network_and_nothing_of_the_user`.
- **L2.** The `psl` crate has the public suffix list built in, both its parts. A `Domain` attribute
  that is a public suffix is refused, also in saved cookies that are read back. A list is as new as
  the crate: `cargo update -p psl` is part of making a release. Test:
  `no_cookie_for_a_whole_public_suffix`.
- **L3.** `RLIMIT_NPROC` counts all processes of the user, but since Linux 5.14 those of each user
  namespace apart. A renderer enters one of its own before it reads anything, gives up the rights
  it has there, and limits itself to 512 threads. It tries out whether the limit holds. Where it
  does not (an older kernel, the superuser, a system that denies new namespaces) the broker counts
  the renderer's threads four times a second and ends one with more; it can then still use up the
  quota for that long. Tests: `threads` in `lode-sandbox`, `a_child_with_too_many_threads_ends`.
