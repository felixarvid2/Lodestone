# M5 verification on Linux

The [modern sites milestone](COMPETITIVE_ENGINE_PLAN.md) meets its 80-page
target on version 1 of the controlled corpus. On this evidence the owner
declared M5 reached on 2026-12-21; the limits below still apply. This assessment applies to
the specified desktop viewport and local tasks. Live services and general
browsing safety remain unverified.

| Requirement | Evidence | Scope |
| --- | --- | --- |
| Incremental layout | [Step 7](design/INVALIDATION_AND_NODE_IDS.md#step-7-first-supported-case) and differential tests | Moving mixed normal-flow runs and nested blocks reduced the repeated layout count from 67 to 3. Other contexts can fall back to full layout. |
| Linux renderer with scripts | [Isolation tests](../shell/tests/isolated.rs) and [sandbox replay](../tests/sites/isolated.py) | Real child processes, mandatory seccomp. Landlock unavailable on the measurement host. |
| Transitions and animations | [Animation and compositor coverage](design/GPU_COMPOSITOR.md#transform-and-opacity-animation) | CSS transitions, keyframes, document timeline and independent transform and opacity layers. |
| Inline SVG | [SVG subset](../crates/lode-svg/README.md) | Bounded inline snapshots, including icons. No interactive SVG document. |
| Off-thread GPU scrolling | [Recorded GPU measurements](design/GPU_COMPOSITOR.md) | Integrated Intel GPU, main thread held, 60 Hz on 98/98 scrollable desktop and 100/100 mobile views. The mobile views were 130 CSS px wide by a mistake in the test ([corrected on 2026-12-24](design/GPU_COMPOSITOR.md)); a real phone size is not measured yet. Separate from the CPU sandbox replay. |
| 80 usable pages out of 100 | [Per-page observations](../tests/sites/m5-review.csv) | 100 completed tasks and 100 passing visual scores. 98 passed visual review at default zoom, 100 with reading reflow. |

## Corpus review, 2026-12-21

At 800 × 600, scale 1, each page had to meet the existing SSIM floor and
per-page regression limit against the Chromium references, complete the
keyboard and pointer exercise with an observable outcome, and show readable
primary content. The last check was a visual inspection of all 100 initial
viewport captures for covered headings, blank pages, unreadable blocks or
obstructions to the main content. It was an agent review. No human study,
accessibility assessment or claim about the full page is implied.

Mean similarity was 93.67/100, minimum 84.27 on 018. The WebDriver and
sandbox task reports matched. 93 pages scrolled. The following two captures
were excluded from the usability count even though both passed the automated
checks. The same overlap is visible in the Chromium reference for each.

- **033**. The two rotated phone illustrations obscure the product headline.
- **046**. The Jekyll logo fallback overlaps the first line of the headline.

Missing archive assets can also leave fallback labels or empty icons,
especially on Jekyll, PostgreSQL and Django. The product examples have
placeholder photography. The [archive](../tests/sites/README.md) removes
most site scripts, and many tasks check a local action such as typing or
reaching an article section. Recheck the images when inputs change.

## Reading reflow, 2026-12-21

**100/100 first viewports were readable with reading reflow enabled.**
The default remains 98/100. Both passes used the same archived pages,
scripts, 800 × 600 device pixels, base scale 1 and Linux sandbox. Default
captures matched the earlier review byte for byte. Of the 100 captures
made with `--readable`, 98 were identical to the defaults. Visual review
of the other two confirmed the following changes.

- **033 at 110%**. The phones disappear at the narrower CSS viewport.
  “Designed for engineers”, the subheading and both links are unobstructed.
- **046 at 150%**. The missing logo's label and navigation stack above the
  full introduction. The logo asset remains absent.

Each new image also matched a separate manual scale capture pixel for
pixel. CI checks the set of changed pages and those pixel comparisons.
The [CSV](../tests/sites/m5-review.csv) keeps both reviews separate.
Scores and interactive tasks are still measured at default zoom. A narrower
layout can collapse navigation or hide a search field. No claim is made
about input coverage at the adjusted zoom.

## Additional flows

Five repeatable workflows exercised local search and navigation, SQLite's
search menu, invalid and valid form input, a news round trip and product
quantity entry. The shop test observes the quantity on the actual button
click. No transaction or account is involved.

A separate spot check used newly retrieved public GET copies with site
scripts in the isolated Linux shell. The HTTP service could not fetch the
live SQLite site directly on this host. The fixtures ran on loopback with
local paths for selected assets and links, including Django's static files
and the bookstore's own jQuery fallback. Third-party traffic was blocked.
Raw site files are outside the repository. The following observations are
separate from the 100-page result.

| Site | Input | Observed result |
| --- | --- | --- |
| [SQLite](https://www.sqlite.org/index.html) | Open Search, type index, press Enter, then separately follow Documentation | The site's menu focused the field and the browser requested /search?s=d&q=index. The saved results page and documentation page loaded. |
| [Django News](https://www.djangoproject.com/weblog/) | Click the featured fundraising story | The article loaded with the corresponding title and URL. |
| [Books to Scrape](https://books.toscrape.com/) | Select the first book cover | The book detail URL and title matched A Light in the Attic. |

## Boundaries

Keep the [isolation limitations](design/RENDERER_ISOLATION.md#remaining-work)
and independent review on the roadmap. The score does not authorize enabling
scripts by default, changing origin policy or integrating Ferrite.
