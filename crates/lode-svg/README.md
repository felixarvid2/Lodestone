# SVG images

`lode_svg::decode` rasterizes UTF-8 XML to the premultiplied RGBA bitmap used by the
image cache and canvas. The width and height attributes give the natural size, and the
viewBox the ratio when one of them is missing. With neither, the image is sized by the box
it is shown in (CSS Images 3, section 4.3), 300 by 150 at most.
The bitmap has the natural size. `DecodedImage::drawn_at` draws the file again for the box
and the device pixels it is shown in; the last eight such bitmaps are kept.

- The renderer supports svg, g, defs, internal use and symbol, basic shapes and all path
  commands. Elliptical arcs use cubics of at most a quarter turn.
- Presentation attributes, style attributes and simple type, ID and class selectors set
  paint and text properties. Shapes support fills, stroke caps, joins, miter limits and
  dashes, winding and even-odd rules, opacity, transforms, linear and radial gradients
  and user-space clip paths, masks and patterns. Viewports honor preserveAspectRatio.
- Filters: `feBlend`, `feColorMatrix`, `feComponentTransfer`, `feComposite`, `feDropShadow`,
  `feFlood`, `feGaussianBlur`, `feMerge`, `feMorphology` and `feOffset`, with regions, named
  results and both colour spaces. A filter with another primitive is not applied.
- `<image>` shows a raster picture from a `data:` URL. In an inline `<svg>` it shows any image
  that an `<img>` can, from the page's image loader. There are no `load` events at it.
- Text and tspan use bundled lode-text outlines. There is no system font lookup.
- CSS background URLs, list markers, single-URL generated content and img share a cache.
  Marker size defaults to one em. Generated images use the specified box size with
  one em for automatic dimensions. Canvas drawImage uses the same origin decision as img.

The renderer has no external resource resolver. Script, event handlers, external href,
imports, foreignObject, markers and animation are unsupported.
Inline SVG roots are snapshotted as bounded images. Top-level SVG navigation is unsupported.
See [the security model](../../docs/SECURITY_MODEL.md) for budgets and
[the testing guide](../../docs/ENGINE_TESTING.md) for fuzzing.
