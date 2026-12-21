# M5 site corpus v1

The [100 URLs](selection.txt) cover 14 hosts. The first ten are a quick pilot.
The sample includes documentation, project news, public services, design systems
and 16 published Bootstrap and Start Bootstrap examples including shop layouts.
It is weighted toward static, English-language content. Multiple URLs come
from the same site. The shop examples have no checkout backend.

[Per-page results on main](https://felixarvid2.github.io/Lodestone/#sites) ·
[Regression baseline](baseline.json) · [Attribution and terms](NOTICE.md)

Contains public sector information licensed under the
[Open Government Licence v3.0](https://www.nationalarchives.gov.uk/doc/open-government-licence/version/3/).

## Run locally

From the repository root with Python 3.12 and the repository Rust toolchain,
install the comparison tools and build the same test host used for WPT.

```sh
python3 -m venv /tmp/lode-sites
. /tmp/lode-sites/bin/activate
python -m pip install -r tests/sites/requirements.txt
cargo build --locked --release -p lode-webdriver
python -B -m unittest discover -s tests/sites -v
python -B tests/sites/run.py target/release/lode-webdriver --pilot
python -B tests/sites/run.py target/release/lode-webdriver
```

Replay needs only loopback access. The server serves an in-memory archive
(capped at 32 MiB uncompressed) on an ephemeral port. The WebDriver transport
only connects to that port on loopback. Each navigation starts a fresh View
with JavaScript enabled. The optional Chromium recorder blocks service workers
and requests outside the fixture origin. Neither replay submits forms to sites.

The `site-corpus` job runs the full comparison on pull requests. Its
`site-results` artifact contains `results.json`, Lodestone PNGs and absolute
RGB differences for differing scores. Compare e.g. `001.png` with the same
entry in `reference.zip`. The Pages workflow measures main independently and
publishes the summary and per-page scores. It does not publish executable fixtures.

## Reading the results

Both engines render at 800 × 600 CSS pixels, scale 1. Captures precede interactions.
The comparison uses local structural similarity (SSIM) on non-overlapping 8 × 8
tiles per RGB channel, with population moments and the standard 8-bit constants.
We average equally across the native image and a 160 × 120 box reduction, clamp
negative means to zero and scale to 100. Difference is 100 minus similarity.
Font substitution, whitespace and small shifts can materially affect the score.

A page passes the automated usability proxy when it scores **at least 80**
and passes every applicable check. This provisional per-page threshold is
separate from the M5 goal of 80 usable pages. The initial run on 20 December
2026 passed 65 pages on functional checks and 15 on both measures. After fixing
scripted checkbox activation and document height for overflowing pages, all 100
passed the applicable functional checks and 23 met the visual threshold as well.

Bundled Liberation Sans and Open Sans, corrected list margins and alignment,
and support for `:empty` raised the combined result to 82 of 100. Bundled
`system-ui` metrics, a Roboto substitute, support for mixed `:link, :visited`
lists, float clearance and closed disclosure margins raised it to 97 of 100.

**All 100 pages now pass both checks.** Real Open Sans italics fixed the extra
line in the Rust Book. On Jekyll the fallback icon and alternative text now
wrap within the avatar box and the showcase grid fits two columns. With
identical inputs mean similarity rose from 92.65 to 93.66. Scores improved on
24 pages and held steady on 76. Manual usability remains unmeasured.

| Page | Previous | Current |
| --- | ---: | ---: |
| 032 · The Rust Programming Language, structs | 76.70 | 92.47 |
| 047 · Jekyll News | 68.93 | 95.40 |
| 053 · Jekyll Showcase | 76.02 | 97.41 |

| Check | Baseline pass count | What is exercised |
| --- | ---: | --- |
| title, heading, paint | 100/100 each | Chromium title, first h1/h2 or paragraph text, nonuniform pixels |
| box, link | 98/98, 99/99 | Nonempty boxes overlapping the viewport horizontally |
| scroll | 93/93 | Scroll to 240 px, then read an offset over 20 px |
| navigate | 74/74 | Focus a link to a different archived document, press Enter, verify destination URL |
| form | 62/62 | Set a named search or text field and read the value via FormData |
| checkbox | 27/27 | Click a checkbox twice, require change and restoration of its checked state |
| search | 8/8 | Open and close the SQLite search menu via the site's own JavaScript |

Chromium determines which controls and scroll checks apply. Keyboard navigation runs in a
fresh document so pending focus timers from the form and search probes cannot
intercept Enter. The test only navigates to another archived URL. Geometry alone
cannot establish visibility or hit testing. The checkbox probe also fails if
script activation throws. It exercises both initially checked and unchecked inputs.

A full run fails on missing pages, runtime errors, mismatched inputs, changed
coverage, any newly failing check, loss of a passing page or a drop of more
than two similarity points on any page. Other gains cannot offset a loss.
The pilot reports measurements without enforcing the 100-page floor.
When deliberately accepting a new baseline, use `--record` on a full run,
inspect the per-page diff and document the reason in the PR.

## Search, forms and navigation

Run `python -B tests/sites/workflows.py target/release/lode-webdriver` after
building the host above. Add `--chromium` to check the same steps in a local
Chromium with Playwright installed. CI runs the Lodestone cases independently
of the similarity score. All actions use viewport clicks, text insertion and
Enter. The harness reads the DOM for targets and assertions.

- Search a small local index with mixed-case text, follow the SQLite result,
  open Appropriate Uses For SQLite, expand and collapse the table of contents and check its height.
- Open the archived SQLite search menu, check focus and the typed query via
  FormData, dismiss it and navigate to Documentation.
- Try an invalid email in the Bootstrap sign-in example, correct it, toggle
  the checkbox and check that only the valid form emits a submit event.
- Follow Jekyll links from News to Docs and back.

The local index is only served for these workflows. It has no remote search
backend. A submit listener cancels the Bootstrap request after validation.
These tests do not check authentication, external services or live websites.

## Interaction coverage

```sh
python -B tests/sites/interactions.py target/release/lode-webdriver
```

CI writes `site-results/interactions.json`. Use `--capture DIR` for local
pre-click PNGs or `--chromium` for an independent run in the reference host
(requires the recorder dependencies). This test uses the same loopback
archive at 800 × 600. It exercises the View through WebDriver. The isolated
shell has its own integration tests.

On every page Tab must move focus off the body. The wheel must move an
overflowing page. The runner reopens the page, checks visible hit targets,
then sends real pointer input. It can look up to three wheel steps further
when the initial view offers only external links or placeholder buttons.
A local task requires an observed result. Reading requires an initially
offscreen section to become hittable and a wheel return to the start.
Click-only means the listener saw a click with the default action cancelled.
CI requires all 100 input checks and at least 80 local tasks. The existing
pixel and functional gates are separate.

| Observed outcome | Lodestone | Chromium |
| --- | ---: | ---: |
| Typed text appears in the clicked field | 39 | 39 |
| Archived destination loads with content | 35 | 36 |
| Checkbox changes | 2 | 1 |
| Disclosure toggles | 1 | 1 |
| Reach a section and return | 15 | 14 |
| Click only, excluded from local tasks | 8 | 9 |

Both runs moved 93 scrollable views. The action is selected from each
host's visible controls. Page 093 exposed a checkbox in Lodestone and a
local link in Chromium. Page 037 reached a reading target only in Lodestone.
The click-only Lodestone pages were 030–032, 036, 038, 054 and 094–095.
These are reduced captures. A review of the viewports found overlapping
content on 033 and 046 in both hosts. A successful input check does not
guarantee legibility, live-site compatibility, backend operations or
usability for a person with assistive technology.

## Refreshing the corpus

The committed archives are the reproducible inputs. Only maintainers refreshing
them need lxml, Playwright, curl, a local Chromium and public network access
for downloads. The original run used Linux, lxml 6.1.1, Playwright 1.62.0
and Chromium 156.0.8078.79. New upstream content, fonts and browser builds can
change the captures. Use a fresh cache outside the checkout.

```sh
python -m pip install lxml==6.1.1 playwright==1.62.0
cache=$(mktemp -d)
python -B tests/sites/fetch.py "$cache"
python -B tests/sites/archive.py "$cache"
python -B tests/sites/reference.py
python -B tests/sites/run.py target/release/lode-webdriver --record
python -B tests/sites/run.py target/release/lode-webdriver
```

Review rights, sources and active content before regenerating references or
committing assets. The downloader accepts HTTPS 200 responses up to 3,000,000
bytes each, first-party CSS (including Django's static host) and the explicit
[image list](assets.txt). Never commit the raw cache. The packer normalizes HTML,
removes embedded documents, media, scripts, event handlers, form destinations,
nonce and token fields, rewrites links between captures and keeps local styles
and selected images. It restores one hash-reviewed SQLite function and its
click handler. Unarchived images and web fonts are absent. A restrictive response
CSP further limits requests. Only use reviewed inputs with this test harness.

The recorder stores the browser version, expected probes, and hashes of the
selection, archive and probe in `reference.zip`. The baseline additionally
pins the complete reference ZIP. Update notices and coverage tests as needed.
