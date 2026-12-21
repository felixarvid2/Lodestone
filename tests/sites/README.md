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

For an independent check of Classic element screenshots, run
`python -B tests/sites/elements.py target/release/lode-webdriver`. This compares
one heading or header inside each of the 100 viewports against a crop of the
full screenshot, including alpha. It does not update the baseline.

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
24 pages and held steady on 76. See the [separate M5 review](../../docs/M5_VERIFICATION.md) for readability.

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
- Check the product title and sale price, scroll to the quantity field, enter
  three and check the value on the Add to cart click. The observer stops
  at the button. The example has no cart backend.

The local index is only served for these workflows. It has no remote search
backend. A submit listener cancels the Bootstrap request after validation.
These tests do not check authentication, external services or live websites.

## Linux sandbox replay

After building lode-webdriver, run the following from the repository root
on Linux x86-64 or AArch64. The test binary uses the same shell broker as
the window and launches the real renderer and network service.

```sh
cargo test --locked --release -p lode-shell --test isolated --no-run --message-format=json > target/isolated.jsonl
test_binary=$(jq -ser '[.[] | select(.target.name=="isolated" and .executable!=null) | .executable] | select(length==1) | .[0]' target/isolated.jsonl)
python -B tests/sites/isolated.py --shell target/release/lode-shell \
  --webdriver target/release/lode-webdriver --test-binary "$test_binary"
```

The screenshot pass uses untouched archives and requires seccomp, nonblank
800 × 600 output, the same Chromium score threshold and the existing per-page
regression margin. The shell waits for pending resources before capture.
The second pass collects the expressions in the authored tests on WebDriver.
Only those fixed functions are appended to the in-memory local copies. A
private-use key selects each probe and a console message carries its result.
No script evaluation endpoint is added to the shell. Probe key events can
affect activation, so these checks cannot establish user-activation security.
The local driver sends pointer and keyboard input through the broker, checks
the selection via a copy request without touching the clipboard and requires
the same task outcomes. The test-only pipe waits up to ten seconds for
pending resources per step. Only use the reviewed corpus with this harness.

Scores, PNGs and both input reports go to `site-results/isolated`. The
[review CSV](m5-review.csv) records a separate inspection of the first
viewport. It is not a script that assigns readability from a similarity score.

The broker also checks F7-style caret browsing on all 100 pages without
instrumentation. Ctrl+Home and Ctrl+End go to opposite document edges.
Shift+Arrow must produce a nonempty selection and a plain arrow must
collapse it. Ctrl+C is checked through the copy event, with no system
clipboard access. The test does not check the identity of
the first or last glyph.

### Optional reading reflow

Press F9 at the top of a page in the ordinary shell window (Ctrl+0 resets
zoom). For a viewport PNG, including in isolation, pass `--readable`.
The [engine](../../crates/lodestone/src/reading.rs) checks large text for
overlap with missing-image labels or empty, transformed, absolutely
positioned decoration. It tries page zoom 1.1 and then 1.5, keeping the
first layout where the same text node is exposed and no sampled overlap
remains. If neither works the original zoom is restored. Existing zoom
and vertical scrolling suppress the command. Like manual zoom, trials
can fire resize events and reload responsive resources.

This heuristic uses the selection collector (250,000 fragments maximum),
up to 32 image label runs and 16 text runs of at least 24 CSS px font size
and 12 CSS px width. It samples four points per run, at most three passes.
Hit stacks do not measure pixel contrast, and small or transformed text,
pointer-transparent covers or embedded documents can escape detection.

The isolated test also writes `site-results/isolated/reading`. It checks
that only 033 and 046 change and that each matches manual reflow. Review
new differences visually. The separate default pass keeps the full
Chromium comparison and the original task gates.

### Find in archived text

The isolated pass also searches for the longest word of each recorded
Chromium heading (the first in a tie). It uses `--find-ignore-accents` and
requires `--find-index 1` to succeed. The word can occur anywhere in the
rendered text. This verifies a selectable match on each page, not its
specific location. Inspect `site-results/isolated/find` for screenshots.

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
Reading requires an initially offscreen section to become hittable and a
wheel return to the start. CI requires all 100 input checks and **100 local
tasks**. Each row has a `completed` flag. A cancelled click alone, an unknown
action or a missing result fails the task. The existing pixel and functional
gates are separate.

These pages require specific outcomes on both hosts.

- On 030–032 and 094–095, click the book chapter permalink. The URL must
  gain the expected fragment and the corresponding visible heading must
  match `:target` and contain the clicked link.
- On 036, drag across the text bounds of the cover heading. The selection
  must read “Cover your page.” The test uses a Range for geometry only.
- On 037 and 038, reach “Sample blog post” and the final dashboard row
  starting with 1,015 respectively, then scroll back to the top.
- On 054, allow up to 14 wheel steps of 460 CSS pixels to reach the archive
  links more than 6000 pixels down. Follow the Rust 1.90.0 announcement
  and check both the local URL and the destination title.

| Observed outcome | Lodestone | Chromium |
| --- | ---: | ---: |
| Typed text appears in the clicked field | 39 | 39 |
| Archived destination loads with content | 36 | 37 |
| Checkbox changes | 2 | 1 |
| Disclosure toggles | 1 | 1 |
| Reach a section and return | 16 | 16 |
| Follow a chapter permalink | 5 | 5 |
| Select the cover heading | 1 | 1 |
| **Completed local tasks** | **100** | **100** |

Both runs moved 93 scrollable views. The action is selected from each
host's visible controls. Page 093 exposed a checkbox in Lodestone and a
local link in Chromium.
These are reduced captures. A review of the viewports found overlapping
content on 033 and 046 in both hosts at default zoom. Reading reflow resolves both. A successful input check does not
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
