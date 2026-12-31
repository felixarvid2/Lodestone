//! The SVG DOM (`svg.js`): the value types, the lists, the `SVGAnimated*` interfaces and the
//! members of the element interfaces that use them. Everything is one lazily installed binding
//! (see `lazy.rs`): the first use of any of it in a context evaluates it. The members are not
//! placeholders of `lazy.rs` but native functions that stay on the prototypes and forward to the
//! binding: there are hundreds of them, and every context pays for each. What JavaScript cannot
//! ask without reading a property the page can change is a hook here.

use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue, NativeFunction, js_string,
    object::{
        FunctionObjectBuilder,
        builtins::{JsArray, JsFunction},
    },
    property::PropertyDescriptor,
};
use lode_dom::{Namespace, NodeId};

use super::lazy::HIDDEN;
use super::{illegal, node, read, this_element, wrap, wrap_opt};

/// The most levels `parentOf` climbs past nodes that are not elements (shadow roots).
const MAX_SKIPPED: usize = 8;

/// The localName of an SVG element, else `undefined`.
fn info(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let Some((id, s)) = args.first().and_then(|v| this_element(v).ok()) else {
        return Ok(JsValue::undefined());
    };
    read(&s, id, |doc| {
        doc.element(id)
            .filter(|e| e.namespace == Namespace::Svg)
            .map_or(JsValue::undefined(), |e| {
                JsString::from(e.name.as_str()).into()
            })
    })
}

fn owner_svg(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let owner = {
        let doc = s.doc()?;
        doc.ancestors(id).find(|&node| {
            doc.is_element(node, "svg")
                && doc
                    .element(node)
                    .is_some_and(|el| el.namespace == Namespace::Svg)
        })
    };
    wrap_opt(&s, owner)
}

/// `[x, y, width, height]` of `getBBox()`, in the element's own coordinates.
fn bbox(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let doc = s.doc()?;
    if !doc
        .element(id)
        .is_some_and(|e| e.namespace == Namespace::Svg)
    {
        return Err(illegal());
    }
    // A shape has its box in its attributes, unless they depend on the viewport or a rule can
    // give others.
    let animated_percent = lode_css::animated_attributes(&doc, id)
        .iter()
        .any(|(_, value)| value.contains('%'));
    let own = !lode_css::has_geometry_rules()
        && !animated_percent
        && doc.element(id).is_some_and(|e| {
            let shape = "rect circle ellipse line polyline polygon path";
            shape.split(' ').any(|s| s == e.name) && !e.attrs.iter().any(|a| a.value.contains('%'))
        });
    let shape = |doc: &lode_dom::Document| {
        let mut budget = 65536;
        lode_svg::inline::source(doc, id, true, &mut budget)
            .and_then(|xml| lode_svg::shape_bounds(&xml, (300., 150.)))
    };
    let bounds = if own {
        shape(&doc)
    } else {
        drop(doc);
        super::cssom::query(&s, |host, doc| {
            Ok(host.shape_box(doc, id)?.or_else(|| shape(doc)))
        })?
    }
    .unwrap_or_default();
    Ok(JsArray::from_iter(bounds.map(|v| JsValue::from(f64::from(v))), ctx).into())
}

/// `getTotalLength()` of a shape, or with a distance the point there as `[x, y]`.
fn outline(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let styled = if lode_css::has_geometry_rules() {
        super::cssom::query(&s, |host, doc| host.shape_source(doc, id))?
    } else {
        None
    };
    let outline = {
        let mut budget = 65536;
        let doc = s.doc()?;
        styled
            .or_else(|| lode_svg::inline::source(&doc, id, true, &mut budget))
            .and_then(|xml| lode_svg::bounds::Outline::of(&xml, (300., 150.)))
    };
    let Some(distance) = args.get(1).and_then(JsValue::as_number) else {
        return Ok(f64::from(outline.map_or(0., |o| o.length())).into());
    };
    let (x, y) = outline
        .and_then(|o| o.point(distance as f32))
        .unwrap_or_default();
    Ok(JsArray::from_iter([x, y].map(|v| JsValue::from(f64::from(v))), ctx).into())
}

/// The bounding client rect as `[x, y, width, height]`.
fn client_rect(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let rect = super::cssom::query(&s, |host, doc| host.bounding_rect(doc, id))?;
    Ok(JsArray::from_iter(rect.map(JsValue::from), ctx).into())
}

/// The parent element, across a shadow boundary too, or `null`. With `true` as the second
/// argument instead whether the element is in its document.
fn parent(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    if args.get(1).is_some_and(JsValue::to_boolean) {
        let connected = {
            let doc = s.doc()?;
            node::relation::composed_root(&doc, id) == doc.root()
        };
        return Ok(connected.into());
    }
    let found: Option<NodeId> = {
        let doc = s.doc()?;
        std::iter::successors(doc.node(id).parent(), |&n| doc.node(n).parent())
            .take(MAX_SKIPPED)
            .find(|&n| doc.element(n).is_some())
    };
    wrap_opt(&s, found)
}

/// `[value, attribute]` of the reference of an element: `href`, else the XLink one, and the
/// name to set it by.
fn href(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    const XLINK: &str = "http://www.w3.org/1999/xlink";
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let (value, name) = read(&s, id, |doc| {
        let attrs = doc.element(id).map_or(&[][..], |e| e.attrs.as_slice());
        let named = attrs.iter().filter(|a| a.name == "href");
        if let Some(a) = named.clone().find(|a| a.is_plain()) {
            return (a.value.clone(), "href".to_owned());
        }
        named
            .into_iter()
            .find(|a| a.prefix.as_deref() == Some("xlink") || a.namespace.as_deref() == Some(XLINK))
            .map_or((String::new(), "href".to_owned()), |a| {
                let name = a
                    .prefix
                    .as_ref()
                    .map_or_else(|| "href".to_owned(), |p| format!("{p}:href"));
                (a.value.clone(), name)
            })
    })?;
    let pair = [value, name].map(|v| JsValue::from(JsString::from(v.as_str())));
    Ok(JsArray::from_iter(pair, ctx).into())
}

/// The first element with the id inside an `<svg>`.
fn by_id(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let wanted = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    if wanted.is_empty() {
        return Ok(JsValue::null());
    }
    let found = read(&s, id, |doc| {
        doc.descendants(id).find(|&n| {
            n != id
                && doc
                    .element(n)
                    .is_some_and(|e| e.attr("id") == Some(&wanted))
        })
    })?;
    match found {
        Some(node) => wrap(&s, node),
        None => Ok(JsValue::null()),
    }
}

/// The UTF-16 length of the text in an element.
fn characters(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let count = read(&s, id, |doc| doc.text_content(id).encode_utf16().count())?;
    Ok(JsValue::from(count as f64))
}

fn remove_attribute(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let name = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    node::remove_named_attribute(&s, id, &name)?;
    super::observer::after_mutation(ctx)?;
    Ok(JsValue::undefined())
}

/// What tells that a document may have changed.
fn revision(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let revision = read(&s, id, lode_dom::Document::tree_revision)?;
    Ok(JsValue::from(revision as f64))
}

/// The animated value of an SVG attribute at the document's SMIL time, or null.
fn animated(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let name = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    let value = read(&s, id, |doc| lode_css::animated_attribute(doc, id, &name))?;
    Ok(match value {
        Some(value) => JsString::from(value.as_str()).into(),
        None => JsValue::null(),
    })
}

fn pause_animations(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_element(args.first().ok_or_else(illegal)?)?;
    s.doc_mut()?.set_smil_paused(true);
    Ok(JsValue::undefined())
}

fn unpause_animations(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_element(args.first().ok_or_else(illegal)?)?;
    s.doc_mut()?.set_smil_paused(false);
    Ok(JsValue::undefined())
}

fn animations_paused(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_element(args.first().ok_or_else(illegal)?)?;
    Ok(s.doc()?.smil_paused().into())
}

fn current_time(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_element(args.first().ok_or_else(illegal)?)?;
    Ok(s.doc()?.smil_time().into())
}

fn set_current_time(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let seconds = args.get(1).and_then(JsValue::as_number).unwrap_or(0.0);
    s.doc_mut()?.set_smil_time(seconds);
    Ok(JsValue::undefined())
}

pub(super) static BINDING: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("svg.js"),
    hooks: &[
        info,
        bbox,
        outline,
        owner_svg,
        client_rect,
        parent,
        href,
        by_id,
        characters,
        remove_attribute,
        revision,
        animated,
        pause_animations,
        unpause_animations,
        animations_paused,
        current_time,
        set_current_time,
    ],
};

/// The interfaces the binding puts on the global.
const GLOBALS: &str = "SVGNumberList SVGLengthList SVGPointList SVGStringList SVGTransformList \
    SVGAnimatedLength SVGAnimatedAngle SVGAnimatedRect SVGAnimatedPreserveAspectRatio \
    SVGAnimatedLengthList SVGAnimatedNumberList SVGAnimatedTransformList SVGAnimatedNumber \
    SVGAnimatedInteger SVGAnimatedEnumeration SVGAnimatedBoolean SVGAnimatedString SVGNumber \
    SVGLength SVGAngle SVGPoint SVGRect SVGMatrix SVGTransform SVGPreserveAspectRatio \
    SVGUnitTypes";

const BOX: &str = "x y width height";
/// The region and result of a filter primitive.
const PRIMITIVE: &str = "x y width height result";

/// The attributes each interface gets from the binding, then its operations. An interface may
/// have several rows.
#[rustfmt::skip]
const MEMBERS: &[(&str, &str, &str)] = &[
    ("SVGElement", "className ownerSVGElement", ""),
    ("SVGGraphicsElement", "transform", "getBBox getCTM getScreenCTM"),
    ("SVGGraphicsElement", "nearestViewportElement farthestViewportElement requiredExtensions systemLanguage", ""),
    ("SVGAnimationElement", "requiredExtensions systemLanguage", ""),
    ("SVGGeometryElement", "pathLength", "getTotalLength getPointAtLength"),
    ("SVGRectElement", "x y width height rx ry", ""),
    ("SVGCircleElement", "cx cy r", ""),
    ("SVGEllipseElement", "cx cy rx ry", ""),
    ("SVGLineElement", "x1 y1 x2 y2", ""),
    ("SVGPolylineElement", "points animatedPoints", ""),
    ("SVGPolygonElement", "points animatedPoints", ""),
    ("SVGSVGElement", "x y width height viewBox preserveAspectRatio zoomAndPan currentScale currentTranslate",
        "createSVGNumber createSVGLength createSVGAngle createSVGPoint createSVGRect createSVGMatrix \
         createSVGTransform createSVGTransformFromMatrix getElementById suspendRedraw unsuspendRedraw \
         unsuspendRedrawAll forceRedraw pauseAnimations unpauseAnimations animationsPaused \
         getCurrentTime setCurrentTime"),
    ("SVGViewElement", "zoomAndPan viewBox preserveAspectRatio", ""),
    ("SVGAElement", "href target download rel hreflang type ping referrerPolicy", ""),
    ("SVGUseElement", "href x y width height", ""),
    ("SVGImageElement", "href x y width height preserveAspectRatio crossOrigin decoding", ""),
    ("SVGForeignObjectElement", BOX, ""),
    ("SVGMPathElement", "href", ""),
    ("SVGScriptElement", "href type", ""),
    ("SVGStyleElement", "type media title", ""),
    ("SVGTextContentElement", "textLength lengthAdjust", "getNumberOfChars getComputedTextLength"),
    ("SVGTextPositioningElement", "x y dx dy rotate", ""),
    ("SVGTextPathElement", "href startOffset method spacing", ""),
    ("SVGGradientElement", "href gradientUnits gradientTransform spreadMethod", ""),
    ("SVGLinearGradientElement", "x1 y1 x2 y2", ""),
    ("SVGRadialGradientElement", "cx cy r fx fy fr", ""),
    ("SVGStopElement", "offset", ""),
    ("SVGPatternElement", "href x y width height viewBox preserveAspectRatio patternUnits patternContentUnits patternTransform requiredExtensions systemLanguage", ""),
    ("SVGClipPathElement", "clipPathUnits transform", ""),
    ("SVGMaskElement", "x y width height maskUnits maskContentUnits requiredExtensions systemLanguage", ""),
    ("SVGFilterElement", "x y width height href filterUnits primitiveUnits", ""),
    ("SVGMarkerElement", "viewBox preserveAspectRatio refX refY markerWidth markerHeight markerUnits orientAngle orientType", "setOrientToAuto setOrientToAngle"),
    ("SVGSymbolElement", "viewBox preserveAspectRatio", ""),
    ("SVGFEBlendElement", PRIMITIVE, ""),
    ("SVGFEBlendElement", "in1 in2 mode", ""),
    ("SVGFEColorMatrixElement", PRIMITIVE, ""),
    ("SVGFEColorMatrixElement", "in1 type values", ""),
    ("SVGFEComponentTransferElement", PRIMITIVE, ""),
    ("SVGFEComponentTransferElement", "in1", ""),
    ("SVGFECompositeElement", PRIMITIVE, ""),
    ("SVGFECompositeElement", "in1 in2 operator k1 k2 k3 k4", ""),
    ("SVGFEConvolveMatrixElement", PRIMITIVE, ""),
    ("SVGFEConvolveMatrixElement", "in1 orderX orderY kernelMatrix divisor bias targetX targetY edgeMode kernelUnitLengthX kernelUnitLengthY preserveAlpha", ""),
    ("SVGFEDiffuseLightingElement", PRIMITIVE, ""),
    ("SVGFEDiffuseLightingElement", "in1 surfaceScale diffuseConstant", ""),
    ("SVGFESpecularLightingElement", PRIMITIVE, ""),
    ("SVGFESpecularLightingElement", "in1 surfaceScale specularConstant specularExponent", ""),
    ("SVGFEDisplacementMapElement", PRIMITIVE, ""),
    ("SVGFEDisplacementMapElement", "in1 in2 scale xChannelSelector yChannelSelector", ""),
    ("SVGFEDistantLightElement", "azimuth elevation", ""),
    ("SVGFEPointLightElement", "x y z", ""),
    ("SVGFESpotLightElement", "x y z pointsAtX pointsAtY pointsAtZ limitingConeAngle specularExponent", ""),
    ("SVGFEDropShadowElement", PRIMITIVE, ""),
    ("SVGFEDropShadowElement", "in1 dx dy stdDeviationX stdDeviationY", "setStdDeviation"),
    ("SVGFEGaussianBlurElement", PRIMITIVE, ""),
    ("SVGFEGaussianBlurElement", "in1 stdDeviationX stdDeviationY", "setStdDeviation"),
    ("SVGFEGaussianBlurElement", "edgeMode", ""),
    ("SVGFEFloodElement", PRIMITIVE, ""),
    ("SVGFEImageElement", PRIMITIVE, ""),
    ("SVGFEImageElement", "href preserveAspectRatio", ""),
    ("SVGFEMergeElement", PRIMITIVE, ""),
    ("SVGFEMergeNodeElement", "in1", ""),
    ("SVGFEMorphologyElement", PRIMITIVE, ""),
    ("SVGFEMorphologyElement", "in1 operator radiusX radiusY", ""),
    ("SVGFEOffsetElement", PRIMITIVE, ""),
    ("SVGFEOffsetElement", "in1 dx dy", ""),
    ("SVGFETileElement", PRIMITIVE, ""),
    ("SVGFETileElement", "in1", ""),
    ("SVGFETurbulenceElement", PRIMITIVE, ""),
    ("SVGFETurbulenceElement", "baseFrequencyX baseFrequencyY numOctaves seed stitchTiles type", ""),
    ("SVGComponentTransferFunctionElement", "type tableValues slope intercept amplitude exponent offset", ""),
];

/// The attributes with a setter.
const SETTABLE: &[(&str, &str)] = &[
    ("SVGSVGElement", "zoomAndPan"),
    ("SVGSVGElement", "currentScale"),
    ("SVGViewElement", "zoomAndPan"),
    ("SVGAElement", "download"),
    ("SVGAElement", "rel"),
    ("SVGAElement", "hreflang"),
    ("SVGAElement", "type"),
    ("SVGAElement", "ping"),
    ("SVGAElement", "referrerPolicy"),
    ("SVGImageElement", "crossOrigin"),
    ("SVGImageElement", "decoding"),
    ("SVGScriptElement", "type"),
    ("SVGStyleElement", "type"),
    ("SVGStyleElement", "media"),
    ("SVGStyleElement", "title"),
];

/// The context's `ensure` of the binding.
struct Members(JsObject);

/// Installs the binding if it is not yet, and gives its function for the member `slot`
/// (`Interface.member`): of an attribute the getter (0) or the setter (1).
fn member(slot: usize, half: u8, ctx: &mut Context) -> JsResult<JsObject> {
    let (interface, name) = slot_names(slot).ok_or_else(illegal)?;
    let ensure = ctx.get_data::<Members>().ok_or_else(illegal)?.0.clone();
    let table = ensure.call(&JsValue::undefined(), &[], ctx)?;
    let key = JsString::from(format!("{interface}.{name}").as_str());
    let mut found = table.as_object().ok_or_else(illegal)?.get(key, ctx)?;
    if let Some(pair) = found.as_object().filter(|o| !o.is_callable()) {
        found = pair.get(u32::from(half), ctx)?;
    }
    found.as_object().ok_or_else(illegal)
}

/// Every member as `(interface, name)`: the attributes of a row, then its operations.
fn slots() -> impl Iterator<Item = (&'static str, &'static str, bool)> {
    MEMBERS
        .iter()
        .flat_map(|&(interface, attributes, operations)| {
            let attributes = attributes.split_ascii_whitespace();
            let operations = operations.split_ascii_whitespace();
            attributes
                .map(move |name| (interface, name, false))
                .chain(operations.map(move |name| (interface, name, true)))
        })
}

fn slot_names(slot: usize) -> Option<(&'static str, &'static str)> {
    slots()
        .nth(slot)
        .map(|(interface, name, _)| (interface, name))
}

/// A native function that forwards to the binding's function for `slot`.
fn forwarder(ctx: &mut Context, name: &str, slot: usize, half: u8) -> JsFunction {
    let call = NativeFunction::from_copy_closure(move |this, args, ctx| {
        member(slot, half, ctx)?.call(this, args, ctx)
    });
    FunctionObjectBuilder::new(ctx.realm(), call)
        .name(JsString::from(name))
        .length(usize::from(half))
        .build()
}

/// Puts the members on the interface prototypes, as native functions, and defers the binding
/// behind them. The interfaces must exist, and no page script may have run.
pub(super) fn install(ctx: &mut Context, lazy: &super::lazy::Lazy) -> JsResult<()> {
    let global = ctx.global_object();
    let mut proto: Option<(&str, JsObject)> = None;
    for (slot, (interface, name, operation)) in slots().enumerate() {
        if proto.as_ref().is_none_or(|(of, _)| *of != interface) {
            let found = global
                .get(JsString::from(interface), ctx)?
                .as_object()
                .ok_or_else(illegal)?
                .get(js_string!("prototype"), ctx)?
                .as_object()
                .ok_or_else(illegal)?;
            proto = Some((interface, found));
        }
        let target = &proto.as_ref().ok_or_else(illegal)?.1;
        let descriptor = PropertyDescriptor::builder()
            .enumerable(true)
            .configurable(true);
        let descriptor = if operation {
            descriptor
                .value(forwarder(ctx, name, slot, 0))
                .writable(true)
        } else {
            let get = forwarder(ctx, &format!("get {name}"), slot, 0);
            let set = SETTABLE
                .contains(&(interface, name))
                .then(|| forwarder(ctx, &format!("set {name}"), slot, 1));
            match set {
                Some(set) => descriptor.get(get).set(set),
                None => descriptor.get(get),
            }
        };
        target.define_property_or_throw(JsString::from(name), descriptor, ctx)?;
    }
    let surface: Vec<_> = GLOBALS
        .split_ascii_whitespace()
        .map(|name| (&global, name, HIDDEN))
        .collect();
    let ensure = lazy.defer(ctx, &BINDING, &surface)?;
    ctx.insert_data(Members(ensure));
    Ok(())
}
