# SVG images

`lode_svg::decode` rasterizes UTF-8 XML to the premultiplied RGBA bitmap used by the
image cache and canvas. Width and height give the intrinsic dimensions. A missing axis
uses the viewBox ratio when available. With neither dimension the viewBox supplies
both, falling back to 300 by 150. Rendering happens at intrinsic size.

- The renderer supports svg, g, defs, internal use and symbol, basic shapes and all path
  commands. Elliptical arcs use cubics of at most a quarter turn.
- Presentation attributes, style attributes and simple type, ID and class selectors set
  paint and text properties. Shapes support fills, stroke caps, joins, miter limits and
  dashes, winding and even-odd rules, opacity, transforms, linear and radial gradients
  and user-space clip paths. Viewports honor preserveAspectRatio.
- Text and tspan use bundled lode-text outlines. There is no system font lookup.
- CSS background URLs, list markers, single-URL generated content and img share a cache.
  Marker size defaults to one em. Generated images use the specified box size with
  one em for automatic dimensions. Canvas drawImage uses the same origin decision as img.

The renderer has no external resource resolver. Script, event handlers, external href,
imports, foreignObject, filters, masks, patterns, markers and animation are unsupported.
Inline SVG roots are snapshotted as bounded images. Links inside them are inert. Top-level SVG navigation is unsupported.
See [the security model](../../docs/SECURITY_MODEL.md) for budgets and
[the testing guide](../../docs/ENGINE_TESTING.md) for fuzzing.
