# Lodestone for AI agents (MCP)

`lode-shell --mcp` opens the isolated window and serves the
[Model Context Protocol](https://modelcontextprotocol.io) on stdin and stdout, so that an AI agent
can use the browser the way a person at the window does. Linux only, like the sandbox. It is what
gate 7 of the [M6 exit test](M6_EXIT_TEST.md) runs.

```sh
cargo build --release -p lode-shell
```

A client starts it as a stdio server. In the `mcpServers` form that many clients read:

```json
{
  "mcpServers": {
    "lodestone": {
      "command": "/path/to/lode-shell",
      "args": ["--mcp", "--allow-network", "--enable-javascript", "--width", "1280", "--height", "800"]
    }
  }
}
```

`--mcp` implies `--isolated`. The other options of an isolated window apply: `--allow-network` (without
it nothing can be opened), `--enable-javascript`, `--cookie-file` (logins last across restarts), `--download-dir`, `--remote-frames`,
`--system-fonts`, `--cpu`. A file or URL to start with is optional. The window needs a display;
`xvfb-run -a lode-shell --mcp --cpu …` works without one. The browser closes when the client closes
its end of the pipe.

## Tools

| Tool | What it does |
|---|---|
| `open_url`, `search` | What the address bar does with an address or a search |
| `back`, `forward`, `reload` | The tab's history |
| `list_tabs`, `new_tab`, `switch_tab`, `close_tab` | Up to four tabs, each with its own renderer |
| `read_page` | The visible text and the numbered controls with their role, name, value and state |
| `screenshot` | The page as a PNG |
| `click`, `hover`, `drag` | The mouse, at a control's number or a position in the screenshot |
| `type`, `press_key` | The keyboard |
| `scroll` | The mouse wheel |
| `find`, `zoom` | Find in page, page zoom |
| `copy`, `paste` | A clipboard of the agent's own |
| `download` | Save or refuse an offered download |
| `wait` | Lets a page go on |

After an action the answer says where the browser is, once the page has nothing pending and its
title and address stand still (at most 8 s). Some pages never stop fetching: once such a page has
had that time, scrolling, hovering, zooming, finding and keys that only move wait at most 1.5 s.
The answer then ends with `Still loading.` A page can still change later: `wait` or read again.

`read_page` gives the part in view, or with `whole` the whole document as it is painted: text and
controls that are hidden, clipped away, behind an opaque box or in a menu that is put away beside
the window are left out. When a form was not sent because a field is wrong, the message at that
field is there as `[message at the field]`. A control's number is
valid until the next `read_page`. A long text comes in parts of 20,000 bytes, and at most 200,000
bytes and 1,000 controls are read.

## What an agent can and cannot do

- The requests run through the window's own input functions, in the same sandboxed windows and
  renderers. Key and mouse events are real (`isTrusted`) and in order with a person's, who can watch
  and use the window at the same time.
- There is no tool for markup, scripts, cookies, the console, files or settings. `open_url` takes
  what the address bar takes: `http` and `https` without credentials.
- The person's clipboard is never read or written for an agent. `copy`, `paste`, Control+C and
  Control+V use one that lives in the server.
- A download is only offered with `--download-dir`, is saved in that folder under a safe name after
  `download` accepts it, and never replaces a file.
- **Everything a page shows is untrusted.** Its text, title, control names and pixels can hold
  instructions meant for the agent (prompt injection). The server says so to the client, puts page
  text in content items of its own and quotes names on one line, but it cannot stop an agent from
  obeying a page. Use a clean profile, and do not give the same agent tools or secrets that a web
  page must not reach.

Tests: `shell/tests/mcp.rs` runs a client against the real window on Xvfb with local pages.
