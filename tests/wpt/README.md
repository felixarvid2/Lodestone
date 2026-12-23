# Vendored WPT CSS reftests

A script-free subset of the web-platform-tests CSS reftests, run by
`crates/lodestone/tests/wpt_css.rs`.

- Source: <https://github.com/web-platform-tests/wpt> at commit
  `5897dd7e32164f2e6af4527caddafad334c164f1` (also in `COMMIT`), directories `css/CSS2/*`,
  `css/css-flexbox`, `css/css-grid`, `css/css-backgrounds`, `css/css-text`, `css/css-values`,
  `css/selectors`, `css/css-cascade`, `css/css-display`, `css/css-sizing`, `css/css-position`,
  `css/css-transforms`, `css/css-color`, plus `fonts/`.
- Licence: web-platform-tests is BSD-3-Clause (`LICENSE.md`, copied unchanged). The test
  files carry the W3C Test Suite licences of their authors; `fonts/Ahem.ttf` is declared public
  domain (CC0 in jurisdictions without one) in its own name table.
- Layout: the files keep their WPT paths (`css/...`, `fonts/...`). `manifest.txt` lists
  `<test> <reference>` pairs, `expected-pass.txt` the tests that pass, `COMMIT` the pinned commit.
- The optional `--include-mismatch` also samples single `rel=mismatch` references.
  Their manifest syntax is `<test> != <reference>`. Both renders must succeed and
  have the same dimensions. Differences must exceed the applicable fuzzy tolerance.
  Default sampling retains the pinned corpus and its regression floor.
- Changes to the files: none except that root-relative URLs (`/fonts/Ahem.ttf`, `/css/...`) were
  rewritten to relative paths, so the tree loads from `file:` URLs without reading outside it.
  Only text files that contained such URLs were touched.
- Refresh: `python3 -I tests/wpt/vendor.py --work <empty scratch dir>` (needs `git` and network
  access; the tests and CI never use the network). The selection rules are in the script. Change
  `PINNED` to move to another WPT commit, then run
  `LODE_WPT_UPDATE=1 cargo test -p lodestone --test integration wpt_css:: -- --nocapture` and update
  `BASELINE` in the test (only ever up) and the numbers in `docs/ENGINE_TESTING.md`.
