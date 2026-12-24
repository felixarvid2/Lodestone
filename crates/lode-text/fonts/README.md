# Bundled fonts

DejaVu fonts 2.37, taken from the Debian `fonts-dejavu-core` package:

- `DejaVuSans.ttf`, `DejaVuSans-Bold.ttf`, `DejaVuSerif.ttf`, `DejaVuSansMono.ttf`

Liberation 2.1.5 from Debian `fonts-liberation` (1:2.1.5-3):

- `LiberationSans-Regular.ttf`, `LiberationSans-Bold.ttf`, `LiberationSans-Italic.ttf`,
  `LiberationSans-BoldItalic.ttf`
- `LiberationSerif-Regular.ttf`, `LiberationSerif-Bold.ttf`, `LiberationSerif-Italic.ttf`,
  `LiberationSerif-BoldItalic.ttf`

Open Sans 1.11 from Debian `fonts-open-sans` (1.11-2):

- `OpenSans-Regular.ttf`, `OpenSans-Bold.ttf`, `OpenSans-Italic.ttf`, `OpenSans-BoldItalic.ttf`

Noto Sans from Debian `fonts-noto-core` (20201225-2):

- `NotoSans-Regular.ttf`, `NotoSans-Bold.ttf`

These files are unmodified. Liberation Sans and Liberation Serif are the generic
`sans-serif` and `serif`, as in Chromium on Linux. Liberation Sans supplies
Arial-compatible advances and approximates Helvetica, Verdana and Roboto;
Liberation Serif has the advances of Times New Roman. Open Sans matches its own
family name. The two Noto Sans faces provide a fixed `system-ui` across hosts.
They are private to this keyword. An explicit "Noto Sans" still needs a web
font or opt-in system fonts. Liberation and Open Sans use real italics at both
weights. The other bundled families use synthetic obliques.
Monospace and missing-glyph fallback use DejaVu.

`ColrV0Test.ttf` is a small test font made for this repository (960 bytes, no
third-party data): 1000 units per em, six glyphs (`A` is a COLR v0 colour glyph
with three layers, `B` a monochrome box), a CPAL table with four entries and
three palettes (untagged, light, dark). It is used by the COLR v0 and
`font-palette` tests (`crates/lode-text/src/color_tests.rs` and
`crates/lodestone/tests/color_fonts.rs`).

`CbdtTest.ttf` and `SbixTest.ttf` are small colour bitmap test fonts made for
this repository (no third-party data) by `make_bitmap_test_fonts.py`: 1000 units
per em, strikes at 8 ppem (solid blue) and 32 ppem (solid red, green for the
`ccmp` ligatures: a skin tone, a ZWJ pair and a flag), one glyph with a 600 px
image and one with data that is not a PNG. They are used by the bitmap glyph
tests of `lode-text` and `lode-paint`.

## License

Noto Sans is distributed under the SIL Open Font License 1.1.
See `LICENSE-Noto.txt` for the copyright and license.
The Liberation fonts are distributed under the SIL Open Font License 1.1.
See `LICENSE-Liberation.txt` for the copyright, reserved names and license.
Open Sans is distributed under Apache 2.0. See `LICENSE-OpenSans.txt` for its
copyright and license.

The DejaVu fonts are derived from Bitstream Vera and are distributed under the
Bitstream Vera license (plus public-domain changes by the DejaVu authors). In
short: the fonts may be used, copied, modified, embedded and redistributed,
including commercially, free of charge, provided the copyright and license
notice is kept with them, the fonts are not sold on their own, and modified
versions do not use the names "Bitstream" or "Vera". The fonts come with no
warranty. The full text is in `LICENSE-DejaVu.txt`.
