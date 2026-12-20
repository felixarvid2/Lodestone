# Bundled fonts

DejaVu fonts 2.37, taken from the Debian `fonts-dejavu-core` package:

- `DejaVuSans.ttf`, `DejaVuSans-Bold.ttf`, `DejaVuSerif.ttf`, `DejaVuSansMono.ttf`

Liberation Sans 2.1.5 from Debian `fonts-liberation` (1:2.1.5-3):

- `LiberationSans-Regular.ttf`, `LiberationSans-Bold.ttf`

Open Sans 1.11 from Debian `fonts-open-sans` (1.11-2):

- `OpenSans-Regular.ttf`, `OpenSans-Bold.ttf`

These files are unmodified. Liberation Sans supplies Arial-compatible advances
and is also the bundled substitute for Helvetica and Verdana. Verdana has
different metrics. Open Sans matches its own family name. Both families use
regular and bold faces and the existing synthetic oblique. Generic families
and missing-glyph fallback still use the original DejaVu set.

`ColrV0Test.ttf` is a small test font made for this repository (960 bytes, no
third-party data): 1000 units per em, six glyphs (`A` is a COLR v0 colour glyph
with three layers, `B` a monochrome box), a CPAL table with four entries and
three palettes (untagged, light, dark). It is used by the COLR v0 and
`font-palette` tests (`crates/lode-text/src/color_tests.rs` and
`crates/lodestone/tests/color_fonts.rs`).

## License

Liberation Sans is distributed under the SIL Open Font License 1.1.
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
