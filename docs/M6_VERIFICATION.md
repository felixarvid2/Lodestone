# M6 verification on Linux

The record of measurements for the [M6 exit test](M6_EXIT_TEST.md). So far gates 1 and
5 have one, and they are development runs: a gate counts when its pass rule is checked on the tested
commit.

## Gate 1: delivery

[Ferrite Lodestone alpha 0.1.0-alpha.2](https://github.com/felixarvid2/Ferrite/releases/tag/lodestone-alpha-v0.1.0-alpha.2),
published on 2026-12-25 as a prerelease of Lodestone `498f754d`. The archive was downloaded from the
release, its checksum compared, and tried on x86-64 Linux under Xvfb:

| Check | Result |
| --- | --- |
| A user account made for this, nothing but the archive | starts, loads a page over HTTP and runs its script in the sandbox (`smoke-test.sh`) |
| Next to Ferrite 0.6.1 from its `.deb`, both open at once, each with a page and its script | both run; closing Lodestone leaves Ferrite open |
| Profiles | `~/.config/ferrite-lodestone` and `~/.local/share/ferrite-lodestone`, mode 700, beside Ferrite's `~/.local/share/ferrite`; each had its own cookie |
| Lodestone's folders taken away | Ferrite starts, and makes none of them again |
| Ferrite's package purged | Lodestone starts and loads a page |

The release that counts is the one built from the tested commit.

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
