# Bundled fonts

DejaVu fonts 2.37, taken from the Debian `fonts-dejavu-core` package:

- `DejaVuSans.ttf`, `DejaVuSans-Bold.ttf`, `DejaVuSerif.ttf`, `DejaVuSansMono.ttf`

`ColrV0Test.ttf` is a small test font made for this repository (960 bytes, no
third-party data): 1000 units per em, six glyphs (`A` is a COLR v0 colour glyph
with three layers, `B` a monochrome box), a CPAL table with four entries and
three palettes (untagged, light, dark). It is used by the COLR v0 and
`font-palette` tests (`crates/lode-text/src/color_tests.rs` and
`crates/lodestone/tests/color_fonts.rs`).

## License

The DejaVu fonts are derived from Bitstream Vera and are distributed under the
Bitstream Vera license (plus public-domain changes by the DejaVu authors). In
short: the fonts may be used, copied, modified, embedded and redistributed,
including commercially, free of charge, provided the copyright and license
notice is kept with them, the fonts are not sold on their own, and modified
versions do not use the names "Bitstream" or "Vera". The fonts come with no
warranty. The full text is in `LICENSE-DejaVu.txt`.
