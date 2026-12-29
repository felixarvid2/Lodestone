# M6 verification on Linux

The record of measurements for the [M6 exit test](M6_EXIT_TEST.md). So far gates 1, 4
and 5 have one, and they are development runs: a gate counts when its pass rule is checked on the tested
commit.

## Gate 1: delivery

[Ferrite Lodestone alpha 0.1.0-alpha.3](https://github.com/felixarvid2/Ferrite/releases/tag/lodestone-alpha-v0.1.0-alpha.3),
published on 2026-12-25 as a prerelease of Lodestone `d79ca73e`. The archive was downloaded from the
release, its checksum compared, and tried on x86-64 Linux under Xvfb:

| Check | Result |
| --- | --- |
| A user account made for this, nothing but the archive | starts, loads a page over HTTP and runs its script in the sandbox (`smoke-test.sh`) |
| Next to Ferrite 0.9.0 from its `.deb`, both open at once, each with a page and its script | both run; closing Lodestone leaves Ferrite open |
| Profiles | `~/.config/ferrite-lodestone` and `~/.local/share/ferrite-lodestone`, mode 700, beside Ferrite's `~/.local/share/ferrite`; each had its own cookie |
| Lodestone's folders taken away | Ferrite starts, and makes none of them again |
| Ferrite's package purged | Lodestone starts and loads a page |

0.1.0-alpha.2 (`498f754d`) passed the same checks, next to Ferrite 0.6.1. The release that counts is
the one built from the tested commit.

## Gate 4: everyday features

Every item has a test that CI runs in the sandboxed mode (the job `test`). Those in
[`isolated.rs`](../shell/tests/isolated.rs) drive the broker and its processes, those in
[`mcp.rs`](../shell/tests/mcp.rs) the real window on a private X server.

| Feature | Tests |
| --- | --- |
| Address bar, search | `an_agent_browses_reads_fills_a_form_and_goes_back`, `isolated_history_typed_navigation_checks_policy_and_preserves_back`; `address_rejects_non_web_targets_and_never_switches_to_search` for the address a search opens |
| Back, forward and reload across origins | `isolated_history_across_origins_reload_and_new_branch` |
| Tabs with a renderer each | `isolated_tabs_keep_separate_renderers_and_live_history_on_the_same_origin`, `an_agent_uses_tabs_and_answers_a_download` |
| POST and a login's round trip | `a_login_form_posts_and_its_cookies_come_back_without_reaching_scripts` |
| Cookies in memory, or kept across restarts | `an_agent_logs_in_and_stays_logged_in_across_a_restart_when_cookies_are_kept` |
| Third-party cookies blocked | `a_link_from_another_site_withholds_strict_cookies_and_a_foreign_frame_has_none`, `a_page_takes_subresources_from_other_origins_without_cookies_or_unchecked_reads` |
| Downloads that ask, to a chosen folder | `an_agent_uses_tabs_and_answers_a_download`, `isolated_download_only_offers_the_confirmed_navigation_response` |
| Copy and paste | `isolated_clipboard_round_trip_uses_paste_events_and_respects_cancellation`, `an_agent_scrolls_finds_zooms_and_copies` |
| Find in page | `indexed_find_snapshots_agree_and_invalid_index_never_writes` and the one above |
| Zoom and the reading reflow | `isolated_zoom_reflows_and_restores_across_restart`, `reading_mode_matches_manual_reflow_in_both_process_models` |
| `Content-Type` charset, system fonts | `isolated_http_charset_precedence_matches_script_text_and_rendered_pixels`, `isolated_named_fonts_use_only_the_supplied_snapshot` |
| GPU by default, the CPU without one | `only_isolated_windows_default_to_gpu`, `a_window_without_a_gpu_driver_falls_back_to_the_cpu` |

The checks with real keys, mouse and clipboard (`shell/tests/isolated_*.py`, which need `xdotool` and
`xclip` and are not in CI) passed on 2026-12-25 with a release build of `780bf71d`: clipboard,
downloads, navigation with search, zoom and find, tabs (on the GPU path, on the CPU, and falling back),
input and wheel.

## Gate 5: performance

Measured on 2026-12-24 on a 4-core Xeon at 2.10 GHz (a cloud machine) without a GPU, over the 37
sites of the [live corpus](../tests/sites-live/README.md) that the proxy there lets through, against
the Chromium of Playwright on the same machine in the same hour.

| Measure | Result | Limit |
| --- | --- | --- |
| First contentful paint, median of the ratios to Chromium | 0.94 (36 sites) | 3 |
| Peak memory, median of the ratios to Chromium | 0.82 (37 sites) | 2 |
| Scrollable sites that scroll on the compositor with the main thread held | 30 of 31 at 1280 × 800 | 95 % |
| The same at a phone's size | 31 of 33 at 390 × 844 @3 | |
| Frames within 1/60 s | not measured: needs a GPU | 60 Hz |

- Every number of the first two is the median of three loads per site and browser. Lodestone ran
  as `--isolated --remote-frames`; the memory is that of the renderer processes, in Chromium as well.
- Over 3 times Chromium's first paint: Target (6.2), Elgiganten (4.2) and React (3.4). Over twice its
  memory: Target (3.5). Target may have served Chromium a small page for robots.
- CBC took 31 s in Chromium, and Discord reported no first paint there. Yahoo's first paint of
  0.08 s here is a blank first view, so its ratio says nothing.
- The site that did not scroll on the compositor is Biltema (026): the wheel is over the cookie
  dialog in the middle of the page, whose listeners may cancel it, so the page is asked first, as
  in Chromium. Beside the dialog it scrolls on the compositor.
  At the phone's size SVT (003) is another: its cookie dialog keeps the wheel with
  `overscroll-behavior: contain`.
- Sites that fit the viewport do not count.

The software renderer there takes about 20 ms for a frame, so 60 Hz has to be measured on a machine
with a GPU:

```sh
LODE_LIVE=$PWD/tests/sites-live/sites.txt LODE_SIZES=1280x800@1 LODE_PAGES=1-50 \
    cargo test --release -p lode-gpu --test compositor scrolling_the_corpus \
    -- --ignored --nocapture
```

Each site is loaded with scripts on and then never pumped again, as if a script held the main
thread. `thread=true` says that the compositor scrolled it, and the last lines count the sites and
frames at display rate.
