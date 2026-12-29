// The API surface of a window, as JSON: every global with the members of its interface or
// namespace ("static:" before those of the constructor), and for the interfaces of which a page
// gets an object without much ado, what is found on that object.
(() => {
  const names = object => Reflect.ownKeys(object).map(key =>
    typeof key === "symbol" ? `[${key.description}]` : key).filter(key => !key.startsWith("__"));
  const chain = object => {
    const found = new Set();
    for (; object && object !== Object.prototype; object = Object.getPrototypeOf(object))
      for (const key of names(object)) found.add(key);
    return [...found];
  };
  const usual = new Set(["length", "name", "prototype", "arguments", "caller", "constructor"]);
  const interfaces = {}, objects = {};
  for (const name of chain(globalThis).sort()) {
    if (!/^[A-Za-z$]/.test(name)) continue;
    let value;
    try { value = globalThis[name]; } catch {}
    const members = [];
    if (typeof value === "function") {
      for (const key of names(value)) if (!usual.has(key)) members.push(`static:${key}`);
      const proto = Object.getOwnPropertyDescriptor(value, "prototype")?.value;
      if (proto && /^[A-Z]/.test(name)) for (const key of names(proto)) if (key !== "constructor") members.push(key);
    } else if (/^(Atomics|CSS|Intl|JSON|Math|Reflect|WebAssembly|console)$/.test(name)) {
      members.push(...names(value));
    }
    interfaces[name] = members.sort();
  }
  const sample = (name, make) => {
    try { const object = make(); if (object) objects[name] = chain(object); } catch {}
  };
  for (const name of Object.keys(interfaces)) if (/Event$/.test(name)) sample(name, () => new globalThis[name]("x", {}));
  const canvas = document.createElement("canvas"), style = document.createElement("style");
  style.textContent = "a { color: red }";
  document.head.append(style);
  const samples = {
    Navigator: () => navigator, Document: () => document, Screen: () => screen, Performance: () => performance,
    History: () => history, Location: () => location, StorageManager: () => navigator.storage,
    Crypto: () => crypto, SubtleCrypto: () => crypto.subtle, Navigation: () => navigation,
    CanvasRenderingContext2D: () => canvas.getContext("2d"), TextMetrics: () => canvas.getContext("2d").measureText("x"),
    ImageData: () => new ImageData(1, 1), OffscreenCanvasRenderingContext2D: () => new OffscreenCanvas(1, 1).getContext("2d"),
    MutationRecord: () => { const o = new MutationObserver(() => {}); o.observe(style, {attributes: true}); style.id = "x"; return o.takeRecords()[0]; },
    TransformStream: () => new TransformStream(), CompressionStream: () => new CompressionStream("gzip"),
    DecompressionStream: () => new DecompressionStream("gzip"), CSSStyleRule: () => style.sheet.cssRules[0],
    CSSUnitValue: () => CSS.px(1), CSSTranslate: () => new CSSTranslate(CSS.px(1), CSS.px(1)), CSSScale: () => new CSSScale(1, 1),
    CSSRotate: () => new CSSRotate(CSS.deg(1)), CSSMathSum: () => new CSSMathSum(CSS.px(1), CSS.px(2)),
    CSSTransformValue: () => new CSSTransformValue([new CSSScale(1, 1)]), DOMQuad: () => new DOMQuad(),
    ClipboardItem: () => new ClipboardItem({"text/plain": "x"}), ShadowRoot: () => document.createElement("div").attachShadow({mode: "open"}),
    Animation: () => new Animation(), FontFace: () => new FontFace("x", "url(x)"), VTTCue: () => new VTTCue(0, 1, "x"),
    IntersectionObserver: () => new IntersectionObserver(() => {}), Selection: () => getSelection(),
    SpeechSynthesisUtterance: () => new SpeechSynthesisUtterance("x"), File: () => new File([], "x"),
    SVGElement: () => document.createElementNS("http://www.w3.org/2000/svg", "g"),
    MathMLElement: () => document.createElementNS("http://www.w3.org/1998/Math/MathML", "math"),
    Element: () => document.createElement("div"), SpeechSynthesis: () => speechSynthesis,
    HTMLElement: () => document.createElement("div"), HTMLVideoElement: () => document.createElement("video"),
    HTMLMediaElement: () => document.createElement("video"),
  };
  for (const tag of ["canvas", "embed", "iframe", "input", "marquee", "object", "script", "template"]) {
    const object = document.createElement(tag);
    sample(object.constructor.name, () => object);
  }
  for (const [tag, name] of [["svg", "SVGSVGElement"], ["path", "SVGGeometryElement"], ["g", "SVGGraphicsElement"],
    ["text", "SVGTextContentElement"], ["style", "SVGStyleElement"], ["script", "SVGScriptElement"], ["image", "SVGImageElement"],
    ["animate", "SVGAnimationElement"]]) sample(name, () => document.createElementNS("http://www.w3.org/2000/svg", tag));
  for (const [name, make] of Object.entries(samples)) sample(name, make);
  const css = document.createElement("div").style;
  interfaces["(CSS properties)"] = chain(css).filter(key => /^[a-z][a-zA-Z]*$/.test(key) && key !== "cssText" && key !== "cssFloat"
    && typeof css[key] === "string").sort();
  return JSON.stringify({interfaces, objects});
})()
