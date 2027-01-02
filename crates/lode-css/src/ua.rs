//! The built-in user-agent stylesheet, modelled on the HTML standard's "Rendering" section.
//!
//! Limitations: `details` / `summary` rendering uses a `::details-content` pseudo-element box in layout; links use `a[href]` rather than `:any-link` (same match, no `:visited`);
//! presentational attributes are mapped in `cascade.rs` and `legacy_html.rs`; `big`/`small` use `larger`/`smaller` (x1.2).
//!
//! MathML script-depth rules use the MathML namespace. Display math defaults
//! to normal and inline math to compact. Author declarations and presentation
//! attributes can override the UA defaults. This does not position scripts.

pub(crate) const UA_CSS: &str = r#"
@namespace m url(http://www.w3.org/1998/Math/MathML);
head, script, style, title, meta, link, base, template, noscript, datalist, audio:not([controls]), [hidden]:not([hidden="until-found" i]) { display: none }
[hidden="until-found" i] { content-visibility: hidden }
/* With scripting on the content is raw text and never gets a box, whatever the page's styles
   say. */
@media (scripting: enabled) { noscript { display: none !important } }

html, body, address, article, aside, blockquote, center, details, dialog, dd, dl, dt, div,
figure, figcaption, footer, form, h1, h2, h3, h4, h5, h6, header, hgroup, hr, main, menu, nav,
ol, p, pre, section, summary, ul, legend, fieldset, dir, listing, plaintext, search, xmp { display: block }

li { display: list-item }
/* CSS Lists 3 §3.1.1: the default styles of a marker box. */
::marker { unicode-bidi: isolate; font-variant-numeric: tabular-nums; white-space: pre; text-transform: none }

/* `details` / `summary` (HTML §15.5.4). The first `summary` child is the disclosure widget; the
   rest of a closed `details` is not rendered (box generation, see lode-layout `box_gen`). A
   `details` without a `summary` child gets the default summary "Details" as generated content
   (the ::before block), with the disclosure glyph spelled in the text because a ::before box has
   no marker. */
details > summary:first-of-type { display: list-item; counter-increment: none; list-style: disclosure-closed inside }
details[open] > summary:first-of-type { list-style-type: disclosure-open }
details:not(:has(> summary))::before { content: "\25B8  Details"; display: block }
details[open]:not(:has(> summary))::before { content: "\25BE  Details" }
/* The content slot of `details` wraps the non-summary children; closed details hide it
   while keeping its principal box (HTML §15.5.4; content-visibility: hidden). */
details::details-content { display: block; content-visibility: hidden }
details[open]::details-content { content-visibility: visible }

table { display: table; box-sizing: border-box; border-spacing: 2px }
caption { display: table-caption; text-align: center }
colgroup { display: table-column-group }
col { display: table-column }
thead { display: table-header-group }
tbody { display: table-row-group }
tfoot { display: table-footer-group }
tr { display: table-row }
thead, tbody, tfoot, tr { vertical-align: middle }
td, th { display: table-cell; padding: 1px; vertical-align: inherit }
th { font-weight: bold; text-align: center }
slot { display: contents }
ruby { display: ruby }
rb { display: ruby-base; white-space: nowrap }
rt { display: ruby-text; font-size: 50%; line-height: normal }
rtc { display: ruby-text-container }
rp { display: none }
q::before { content: open-quote }
q::after { content: close-quote }

body { margin: 8px }

/* Kinds with other margins in quirks mode (see `quirks::quirky_margins`) have a rule each, since
   elements that match the same rules share a style. */
p, pre, listing, plaintext, xmp { margin-top: 1em; margin-bottom: 1em }
dl, ul, ol, menu, dir { margin-top: 1em; margin-bottom: 1em }
blockquote { margin: 1em 40px }
figure { margin: 1em 40px }
dd { margin-left: 40px }
ul, ol, menu, dir { padding-inline-start: 40px }
:is(ul, ol, menu, dir) :is(ul, ol, menu, dir) { margin-top: 0; margin-bottom: 0 }

ul, menu, dir { list-style-type: disc }
ol { list-style-type: decimal }
:is(ul, ol, menu, dir) :is(ul, menu, dir) { list-style-type: circle }
:is(ul, ol, menu, dir) :is(ul, ol, menu, dir) :is(ul, menu, dir) { list-style-type: square }

h1 { font-size: 2em; margin-top: 0.67em; margin-bottom: 0.67em }
h2 { font-size: 1.5em; margin-top: 0.83em; margin-bottom: 0.83em }
h3 { font-size: 1.17em; margin-top: 1em; margin-bottom: 1em }
h4 { font-size: 1em; margin-top: 1.33em; margin-bottom: 1.33em }
h5 { font-size: 0.83em; margin-top: 1.67em; margin-bottom: 1.67em }
h6 { font-size: 0.67em; margin-top: 2.33em; margin-bottom: 2.33em }
h1, h2, h3, h4, h5, h6 { font-weight: bold }

b, strong { font-weight: bolder }
i, em, cite, var, dfn, address { font-style: italic }
mark { background-color: yellow; color: black }
sub { vertical-align: sub; font-size: smaller }
sup { vertical-align: super; font-size: smaller }
a[href] { color: light-dark(#0000EE, #9E9EFF); text-decoration: underline; cursor: pointer }
/* `auto` paints the focus ring: two pixels in the UA focus colour, whatever the width and
   colour; the width and colour here keep the run after an author rule that only replaces the
   style. */
:focus-visible { outline: 2px auto #1A73E8; outline-offset: 1px }
u, ins { text-decoration: underline }
s, strike, del { text-decoration: line-through }

pre, code, kbd, samp, tt, listing, plaintext, xmp { font-family: monospace }
pre, listing, plaintext, xmp { white-space: pre }
nobr { white-space: nowrap }
marquee { display: inline-block; overflow: hidden; white-space: nowrap }
label { cursor: default }
video { object-fit: contain }

hr { color: gray; border: 1px inset; margin: 0.5em auto; overflow: hidden }
center { text-align: -webkit-center }
big { font-size: larger }

[dir=ltr i], [dir=rtl i], [dir=auto i], bdi, output { unicode-bidi: isolate }
[dir=ltr i] { direction: ltr }
[dir=rtl i] { direction: rtl }
bdo, bdo[dir] { unicode-bidi: isolate-override }
small { font-size: smaller }

/* `fieldset` and `legend` (HTML §15.3.13). */
fieldset { margin-inline: 2px; padding-block: 0.35em 0.625em; padding-inline: 0.75em;
  border: 2px groove light-dark(#efefef, #444); min-inline-size: min-content }
legend { padding-inline: 2px }

/* Form controls (HTML §15.5). `<input>`, `<textarea>`, `<select>` and `<button>` are inline-block
   boxes that do not inherit the font; their size comes from `size` / `cols` / `rows` (see the
   presentational hints) and from their content. */
input, textarea, select, button {
  display: inline-block; box-sizing: content-box; margin: 0em; appearance: auto;
  font: 13.3333px Arial; color: light-dark(#000, #fff); text-align: start; text-indent: 0;
  text-transform: none; letter-spacing: normal; word-spacing: normal; text-shadow: none;
  cursor: text
}
input, textarea { background-color: light-dark(#fff, #3b3b3b); border: 2px inset light-dark(#767676, #858585); padding: 1px 2px; white-space: pre }
/* HTML §15.5.1 has `clip`; the text of a field scrolls in a box of its own there, and here in the
   field (layout gives it the automatic minimum size of a box that does not scroll). */
input:not([type=image i], [type=range i], [type=checkbox i], [type=radio i]) { overflow: hidden !important }
input::placeholder, textarea::placeholder { color: light-dark(#757575, #b4b4b4) }
textarea { overflow: hidden; white-space: pre-wrap; overflow-wrap: break-word;
  font-family: monospace; border: 1px solid light-dark(#767676, #858585); padding: 2px }
input[type=search i] { box-sizing: border-box }
input:is([type=date i], [type=time i], [type=datetime-local i], [type=month i], [type=week i]) {
  font-family: monospace; padding: 0; padding-inline-start: 1px
}
/* The border and background of a control whose page sets neither are painted in its own look
   (lode-paint `controls::native_look`), which goes by the ones here. */
select { box-sizing: border-box; background-color: light-dark(#efefef, #6b6b6b); border: 1px solid light-dark(#767676, #858585);
  padding: 0; white-space: pre; overflow: clip; cursor: default }
button, input[type=submit i], input[type=reset i], input[type=button i] {
  box-sizing: border-box; background-color: light-dark(#efefef, #6b6b6b); border: 2px outset light-dark(#000, #fff);
  padding: 1px 6px; text-align: center; cursor: default
}
button { white-space: inherit; overflow: visible }
input[type=checkbox i], input[type=radio i] {
  box-sizing: border-box; margin: 3px 3px 3px 4px; padding: 0;
  border: 0 none; background: none; cursor: default; overflow: visible
}
input[type=radio i] { margin: 3px 3px 0 5px }
input[type=hidden i] { display: none }
/* `input type=range`, `color` and `file`, `progress` and `meter` (HTML §15.5). Range, colour,
   progress and meter are replaced boxes that paint themselves (lode-paint `controls`); the file
   input is a box with a button (`::file-selector-button`) and text. */
input[type=range i] {
  box-sizing: content-box; width: 129px; height: 16px; margin: 2px; padding: 0; border: 0 none;
  background: none; cursor: default; overflow: visible
}
input[type=image i] { box-sizing: border-box; padding: 0; border: 0 none; background: none; cursor: pointer;
  overflow: visible }
input[type=color i] {
  box-sizing: border-box; width: 50px; height: 27px; margin: 0; padding: 4px 2px;
  border: 1px solid #767676; border-radius: 3px; background-color: #efefef; cursor: default;
  overflow: visible
}
input[type=file i] {
  box-sizing: content-box; background: none; border: 0 none; padding: 0; cursor: default;
  text-overflow: ellipsis
}
/* The button of a file input (`::file-selector-button`, CSS Pseudo-Elements 4 §3.5): the same
   look as the other buttons, with a gap before the file name. Author rules override it. */
input[type=file i]::file-selector-button {
  display: inline-block; background-color: light-dark(#efefef, #6b6b6b);
  border: 2px outset light-dark(#000, #fff); padding: 1px 6px; cursor: default;
  color: light-dark(#000, #fff); margin-inline-end: 4px
}
input[type=file i]:disabled::file-selector-button {
  color: light-dark(rgba(16,16,16,0.3), rgba(255,255,255,0.3));
  border-color: light-dark(rgba(118,118,118,0.3), rgba(195,195,195,0.3));
  background-color: light-dark(rgba(239,239,239,0.3), rgba(19,1,1,0.3));
  cursor: default
}
progress, meter {
  display: inline-block; box-sizing: content-box; width: 10em; height: 1em; margin: 0;
  padding: 0; border: 0 none; background: none; appearance: auto; vertical-align: -0.2em;
  cursor: default
}
meter { width: 5em }
/* `iframe` (HTML §15.4.1): a replaced box of 300 x 150 px (lode-layout `replaced`) with an inset
   border; the nested document is painted by lodestone `frames`. */
iframe { border: 2px inset; }
/* The source follows from the size of the box, and so must not give it. */
img:is([sizes=auto i], [sizes^="auto," i]) {
  contain: size !important; contain-intrinsic-size: 300px 150px !important
}
dialog:not([open]), [popover]:not(:popover-open) { display: none }
dialog:modal {
  position: fixed; inset: 0; overflow: auto;
  max-width: calc(100% - 6px - 2em); max-height: calc(100% - 6px - 2em)
}
:fullscreen { position: fixed !important; inset: 0 !important; margin: 0 !important;
              width: 100% !important; height: 100% !important; box-sizing: border-box !important }
:fullscreen::backdrop { background: black }
dialog::backdrop { display: block; position: fixed; inset: 0; background-color: rgba(0,0,0,0.1) }
[popover] { position: fixed; inset: 0; margin: auto; width: fit-content; height: fit-content;
 overflow: auto; border: solid; padding: 0.25em; background-color: canvas; color: canvastext }
dialog {
  position: absolute; inset-inline: 0; width: fit-content; height: fit-content; margin: auto;
  border: solid; padding: 1em; background-color: canvas; color: canvastext
}
option, optgroup { display: none }
option:disabled, optgroup:disabled { color: light-dark(#808080, #aaa) }
input:disabled, textarea:disabled { color: light-dark(#545454, #aaa); border-color: rgba(118,118,118,0.3);
  background-color: light-dark(rgba(239,239,239,0.3), rgba(59,59,59,0.3)); cursor: default }
input[type=file i]:disabled, input[type=image i]:disabled { background: none }
select:disabled { opacity: 0.7; color: light-dark(#808080, #aaa); border-color: rgba(118,118,118,0.3); cursor: default }
button:disabled, input[type=submit i]:disabled, input[type=reset i]:disabled, input[type=button i]:disabled {
  color: light-dark(rgba(16,16,16,0.3), rgba(255,255,255,0.3));
  border-color: light-dark(rgba(118,118,118,0.3), rgba(195,195,195,0.3));
  background-color: light-dark(rgba(239,239,239,0.3), rgba(19,1,1,0.3)); cursor: default
}

/* MathML Core Appendix A, §4.3, §4.5. HTML integration points must
   not turn their HTML children into MathML script elements. */
m|* { font-size: math; display: block math }
m|math { direction: ltr; text-indent: 0; letter-spacing: normal; line-height: normal;
  word-spacing: normal; font-size: inherit; font-style: normal; font-weight: normal;
  display: inline math; math-style: compact; math-depth: 0 }
m|math[display="block" i] { display: block math; math-style: normal }
m|math[display="inline" i] { display: inline math; math-style: compact }
m|semantics > m|*:not(:first-child), m|maction > m|*:not(:first-child) { display: none }
m|merror { border: 1px solid red; background-color: lightyellow }
m|mphantom { visibility: hidden }
m|mtable { display: inline-table; math-style: compact }
m|mtr { display: table-row }
m|mtd { display: table-cell; text-align: center; padding: 0.5ex 0.4em }
m|mfrac { padding-inline: 1px }
m|msub > m|*:not(:first-child), m|msup > m|*:not(:first-child),
m|msubsup > m|*:not(:first-child), m|mmultiscripts > m|*:not(:first-child),
m|munder > m|*:not(:first-child), m|mover > m|*:not(:first-child),
m|munderover > m|*:not(:first-child) { math-depth: add(1); math-style: compact }
m|mfrac > m|* { math-depth: auto-add; math-style: compact }
m|mroot > m|*:not(:first-child) { math-depth: add(2); math-style: compact }

/* Quirks mode (HTML §15.3). */
table { -internal-quirk-font-size: medium; -internal-quirk-font-style: normal;
  -internal-quirk-font-variant: normal; -internal-quirk-font-weight: normal;
  -internal-quirk-line-height: normal; -internal-quirk-white-space: normal;
  -internal-quirk-text-align: start }
input:not([type=image i]), textarea { -internal-quirk-box-sizing: border-box }
form { -internal-quirk-margin-bottom: 1em }
"#;
