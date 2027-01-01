//! The interface objects: constructors, prototypes, the prototype chain and the globals.
//!
//! Each interface is defined in two steps: [`define`] creates the constructor and prototype with
//! the right parent, and the `*_members` function of the module that owns the members adds them
//! (`node::node_members`, `lookup::element_members`, ...). To add an interface or move one in the
//! chain, change this file only; to add a member, change the owning module's `*_members`.
//!
//! Inserting `EventTarget`: define it first with `define(ctx, "EventTarget", None, ...)` and pass
//! `Some(&event_target)` as the parent of `Node` below; nothing else in the chain changes.

use boa_engine::object::ConstructorBuilder;
use boa_engine::property::Attribute;
use boa_engine::{Context, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction};

use super::{
    Builder, Protos, collections, cssom, event_handlers, events, forms, idl, lookup, markup, node,
    tree,
};

/// A defined interface: its global constructor and its prototype.
pub(super) struct Interface {
    pub ctor: JsObject,
    pub proto: JsObject,
}

/// `new X()` and `X()` for an interface without a constructor.
fn illegal_constructor(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Err(JsNativeError::typ()
        .with_message("Illegal constructor")
        .into())
}

/// The elements of an interface with attributes in [`idl`], separated by spaces: what its members
/// accept as `this`. `""` is every HTML element.
fn tags_of(name: &str) -> &'static str {
    match name {
        "HTMLAnchorElement" => "a",
        "HTMLAreaElement" => "area",
        "HTMLFormElement" => "form",
        "HTMLIFrameElement" => "iframe",
        "HTMLImageElement" => "img",
        "HTMLInputElement" => "input",
        "HTMLLinkElement" => "link",
        "HTMLMetaElement" => "meta",
        "HTMLObjectElement" => "object",
        "HTMLScriptElement" => "script",
        "HTMLSelectElement" => "select",
        "HTMLStyleElement" => "style",
        "HTMLTableCaptionElement" => "caption",
        "HTMLTableCellElement" => "td th",
        "HTMLTableElement" => "table",
        "HTMLTableRowElement" => "tr",
        "HTMLTableSectionElement" => "thead tbody tfoot",
        "HTMLTemplateElement" => "template",
        "HTMLTextAreaElement" => "textarea",
        _ => idl::HTML
            .iter()
            .find(|(_, interface)| *interface == name)
            .map_or("", |(tags, _)| tags),
    }
}

/// The element interface for an HTML local name (HTML section 3.2.2). `None` is
/// `HTMLUnknownElement` for names that are not valid custom element names.
pub(super) fn html_interface(local: &str) -> Option<&'static str> {
    if let Some((_, name)) = idl::HTML
        .iter()
        .find(|(tags, _)| tags.split(' ').any(|t| t == local))
    {
        return Some(name);
    }
    Some(match local {
        "a" => "HTMLAnchorElement",
        "area" => "HTMLAreaElement",
        "audio" => "HTMLAudioElement",
        "video" => "HTMLVideoElement",
        "button" => "HTMLButtonElement",
        "canvas" => "HTMLCanvasElement",
        "caption" => "HTMLTableCaptionElement",
        "data" => "HTMLDataElement",
        "datalist" => "HTMLDataListElement",
        "details" => "HTMLDetailsElement",
        "dialog" => "HTMLDialogElement",
        "fieldset" => "HTMLFieldSetElement",
        "form" => "HTMLFormElement",
        "iframe" => "HTMLIFrameElement",
        "img" => "HTMLImageElement",
        "input" => "HTMLInputElement",
        "link" => "HTMLLinkElement",
        "meta" => "HTMLMetaElement",
        "meter" => "HTMLMeterElement",
        "object" => "HTMLObjectElement",
        "optgroup" => "HTMLOptGroupElement",
        "option" => "HTMLOptionElement",
        "output" => "HTMLOutputElement",
        "progress" => "HTMLProgressElement",
        "script" => "HTMLScriptElement",
        "select" => "HTMLSelectElement",
        "slot" => "HTMLSlotElement",
        "source" => "HTMLSourceElement",
        "style" => "HTMLStyleElement",
        "table" => "HTMLTableElement",
        "tbody" | "tfoot" | "thead" => "HTMLTableSectionElement",
        "td" | "th" => "HTMLTableCellElement",
        "template" => "HTMLTemplateElement",
        "textarea" => "HTMLTextAreaElement",
        "time" => "HTMLTimeElement",
        "tr" => "HTMLTableRowElement",
        "track" => "HTMLTrackElement",
        "applet" | "bgsound" | "blink" | "isindex" | "keygen" | "multicol" | "nextid"
        | "spacer" => "HTMLUnknownElement",
        _ if idl::is_plain(local) => "HTMLElement",
        _ => return None,
    })
}

/// Whether the HTML element interface `interface` is the one for `local`.
pub(super) fn interface_has(interface: &str, local: &str) -> bool {
    if interface == "HTMLElement" {
        return idl::is_plain(local) && !local.contains('-');
    }
    html_interface(local) == Some(interface)
}

/// Whether `local` names an element with a real HTML interface (not `HTMLUnknownElement`).
pub(super) fn known_html_element(local: &str) -> bool {
    !local.contains('-') && html_interface(local).is_some_and(|name| name != "HTMLUnknownElement")
}

/// Defines the interface `name` below `parent` (`Object.prototype` and `Function.prototype`
/// when `None`), lets `members` add its properties and registers the global.
pub(super) fn define(
    ctx: &mut Context,
    name: &'static str,
    parent: Option<&Interface>,
    members: impl FnOnce(&mut Builder<'_>),
) -> JsResult<Interface> {
    let ctor = if name == "DocumentFragment" {
        tree::construct_fragment as super::Native
    } else if name == "Text" {
        tree::construct_text
    } else if name == "Comment" {
        tree::construct_comment
    } else if name == "Document" {
        markup::xml::construct
    } else {
        illegal_constructor
    };
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(ctor));
    b.name(name).length(0);
    if let Some(p) = parent {
        b.inherit(Some(p.proto.clone()))
            .custom_prototype(Some(p.ctor.clone()));
    }
    members(&mut b);
    if name.starts_with("HTML") {
        idl::members(&mut b, name, tags_of(name));
        super::legacy::html_members(&mut b, name);
    }
    let c = b.build();
    let ctor: JsObject = c.constructor();
    ctx.register_global_property(
        JsString::from(name),
        ctor.clone(),
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )?;
    Ok(Interface {
        ctor,
        proto: c.prototype(),
    })
}

/// The WebIDL constants of the SVG element interfaces, numbered from 0.
fn svg_constants(b: &mut Builder<'_>, name: &str) {
    let names: &[&'static str] = match name {
        "SVGSVGElement" | "SVGViewElement" => &[
            "SVG_ZOOMANDPAN_UNKNOWN",
            "SVG_ZOOMANDPAN_DISABLE",
            "SVG_ZOOMANDPAN_MAGNIFY",
        ],
        "SVGTextContentElement" => &[
            "LENGTHADJUST_UNKNOWN",
            "LENGTHADJUST_SPACING",
            "LENGTHADJUST_SPACINGANDGLYPHS",
        ],
        "SVGTextPathElement" => {
            constants(
                b,
                &[
                    "TEXTPATH_METHODTYPE_UNKNOWN",
                    "TEXTPATH_METHODTYPE_ALIGN",
                    "TEXTPATH_METHODTYPE_STRETCH",
                ],
            );
            &[
                "TEXTPATH_SPACINGTYPE_UNKNOWN",
                "TEXTPATH_SPACINGTYPE_AUTO",
                "TEXTPATH_SPACINGTYPE_EXACT",
            ]
        }
        "SVGGradientElement" => &[
            "SVG_SPREADMETHOD_UNKNOWN",
            "SVG_SPREADMETHOD_PAD",
            "SVG_SPREADMETHOD_REFLECT",
            "SVG_SPREADMETHOD_REPEAT",
        ],
        "SVGMarkerElement" => {
            constants(
                b,
                &[
                    "SVG_MARKERUNITS_UNKNOWN",
                    "SVG_MARKERUNITS_USERSPACEONUSE",
                    "SVG_MARKERUNITS_STROKEWIDTH",
                ],
            );
            &[
                "SVG_MARKER_ORIENT_UNKNOWN",
                "SVG_MARKER_ORIENT_AUTO",
                "SVG_MARKER_ORIENT_ANGLE",
            ]
        }
        "SVGFEBlendElement" => &[
            "SVG_FEBLEND_MODE_UNKNOWN",
            "SVG_FEBLEND_MODE_NORMAL",
            "SVG_FEBLEND_MODE_MULTIPLY",
            "SVG_FEBLEND_MODE_SCREEN",
            "SVG_FEBLEND_MODE_DARKEN",
            "SVG_FEBLEND_MODE_LIGHTEN",
            "SVG_FEBLEND_MODE_OVERLAY",
            "SVG_FEBLEND_MODE_COLOR_DODGE",
            "SVG_FEBLEND_MODE_COLOR_BURN",
            "SVG_FEBLEND_MODE_HARD_LIGHT",
            "SVG_FEBLEND_MODE_SOFT_LIGHT",
            "SVG_FEBLEND_MODE_DIFFERENCE",
            "SVG_FEBLEND_MODE_EXCLUSION",
            "SVG_FEBLEND_MODE_HUE",
            "SVG_FEBLEND_MODE_SATURATION",
            "SVG_FEBLEND_MODE_COLOR",
            "SVG_FEBLEND_MODE_LUMINOSITY",
        ],
        "SVGFEColorMatrixElement" => &[
            "SVG_FECOLORMATRIX_TYPE_UNKNOWN",
            "SVG_FECOLORMATRIX_TYPE_MATRIX",
            "SVG_FECOLORMATRIX_TYPE_SATURATE",
            "SVG_FECOLORMATRIX_TYPE_HUEROTATE",
            "SVG_FECOLORMATRIX_TYPE_LUMINANCETOALPHA",
        ],
        "SVGFECompositeElement" => &[
            "SVG_FECOMPOSITE_OPERATOR_UNKNOWN",
            "SVG_FECOMPOSITE_OPERATOR_OVER",
            "SVG_FECOMPOSITE_OPERATOR_IN",
            "SVG_FECOMPOSITE_OPERATOR_OUT",
            "SVG_FECOMPOSITE_OPERATOR_ATOP",
            "SVG_FECOMPOSITE_OPERATOR_XOR",
            "SVG_FECOMPOSITE_OPERATOR_ARITHMETIC",
        ],
        "SVGFEConvolveMatrixElement" | "SVGFEGaussianBlurElement" => &[
            "SVG_EDGEMODE_UNKNOWN",
            "SVG_EDGEMODE_DUPLICATE",
            "SVG_EDGEMODE_WRAP",
            "SVG_EDGEMODE_NONE",
        ],
        "SVGFEDisplacementMapElement" => &[
            "SVG_CHANNEL_UNKNOWN",
            "SVG_CHANNEL_R",
            "SVG_CHANNEL_G",
            "SVG_CHANNEL_B",
            "SVG_CHANNEL_A",
        ],
        "SVGFEMorphologyElement" => &[
            "SVG_MORPHOLOGY_OPERATOR_UNKNOWN",
            "SVG_MORPHOLOGY_OPERATOR_ERODE",
            "SVG_MORPHOLOGY_OPERATOR_DILATE",
        ],
        "SVGFETurbulenceElement" => {
            constants(
                b,
                &[
                    "SVG_TURBULENCE_TYPE_UNKNOWN",
                    "SVG_TURBULENCE_TYPE_FRACTALNOISE",
                    "SVG_TURBULENCE_TYPE_TURBULENCE",
                ],
            );
            &[
                "SVG_STITCHTYPE_UNKNOWN",
                "SVG_STITCHTYPE_STITCH",
                "SVG_STITCHTYPE_NOSTITCH",
            ]
        }
        "SVGComponentTransferFunctionElement" => &[
            "SVG_FECOMPONENTTRANSFER_TYPE_UNKNOWN",
            "SVG_FECOMPONENTTRANSFER_TYPE_IDENTITY",
            "SVG_FECOMPONENTTRANSFER_TYPE_TABLE",
            "SVG_FECOMPONENTTRANSFER_TYPE_DISCRETE",
            "SVG_FECOMPONENTTRANSFER_TYPE_LINEAR",
            "SVG_FECOMPONENTTRANSFER_TYPE_GAMMA",
        ],
        _ => return,
    };
    constants(b, names);
}

// Permanent data properties are present even before the first use of media.
fn constants(b: &mut Builder<'_>, names: &[&'static str]) {
    for (n, &name) in names.iter().enumerate() {
        b.static_property(JsString::from(name), n as u32, Attribute::ENUMERABLE);
        b.property(JsString::from(name), n as u32, Attribute::ENUMERABLE);
    }
}

fn track_constants(b: &mut Builder<'_>) {
    constants(b, &["NONE", "LOADING", "LOADED", "ERROR"]);
}

fn media_constants(b: &mut Builder<'_>) {
    constants(
        b,
        &[
            "NETWORK_EMPTY",
            "NETWORK_IDLE",
            "NETWORK_LOADING",
            "NETWORK_NO_SOURCE",
        ],
    );
    constants(
        b,
        &[
            "HAVE_NOTHING",
            "HAVE_METADATA",
            "HAVE_CURRENT_DATA",
            "HAVE_FUTURE_DATA",
            "HAVE_ENOUGH_DATA",
        ],
    );
}

/// Builds every interface and returns the prototypes the wrappers use.
pub(super) fn install(ctx: &mut Context) -> JsResult<Protos> {
    let dom_exception = super::web::exception_proto(ctx)?;
    markup::install_parser(ctx)?;
    // `EventTarget` and the event interfaces; `Node` and `window` inherit from `EventTarget`.
    let (event_target, event_protos) = events::install_interfaces(ctx)?;
    let node = define(ctx, "Node", Some(&event_target), node::node_members)?;
    super::observer::install(ctx)?;
    let character_data = define(ctx, "CharacterData", Some(&node), |b| {
        tree::child_node_members(b);
        tree::character::members(b);
        node::sibling_members(b);
    })?;
    let element = define(ctx, "Element", Some(&node), |b| {
        node::element_members(b);
        node::sibling_members(b);
        node::parent_members(b);
        super::reflection::element_members(b);
        lookup::element_members(b);
        markup::element_members(b);
        tree::child_node_members(b);
        cssom::element_members(b);
        super::shadow::element_members(b);
        super::pseudo::element_members(b);
        super::legacy::element_members(b);
        event_handlers::fullscreen_members(b);
    })?;
    let pseudo_element = define(ctx, "CSSPseudoElement", None, super::pseudo::pseudo_members)?;
    let svg_element = define(ctx, "SVGElement", Some(&element), |b| {
        event_handlers::handler_members(b);
        super::reflection::svg_members(b);
    })?;
    let mut svg = std::collections::HashMap::new();
    let mut extra_svg = std::collections::HashMap::new();
    for &(tag, name, parent) in idl::SVG {
        let parent = svg.get(parent).unwrap_or(&svg_element);
        let interface = define(ctx, name, Some(parent), |b| svg_constants(b, name))?;
        if !tag.is_empty() {
            extra_svg.insert(tag, interface.proto.clone());
        }
        svg.insert(name, interface);
    }
    let mathml_element = define(ctx, "MathMLElement", Some(&element), |b| {
        event_handlers::handler_members(b);
        super::reflection::svg_members(b);
    })?;
    let html_element = define(ctx, "HTMLElement", Some(&element), |b| {
        event_handlers::handler_members(b);
        super::reflection::html_members(b);
    })?;
    let mut extra_html = std::collections::HashMap::new();
    extra_html.insert(
        "a",
        define(
            ctx,
            "HTMLAnchorElement",
            Some(&html_element),
            super::scripts::anchor_members,
        )?
        .proto,
    );
    extra_html.insert(
        "area",
        define(
            ctx,
            "HTMLAreaElement",
            Some(&html_element),
            super::scripts::area_members,
        )?
        .proto,
    );
    for (tags, name) in [
        ("table", "HTMLTableElement"),
        ("caption", "HTMLTableCaptionElement"),
        ("thead tbody tfoot", "HTMLTableSectionElement"),
        ("tr", "HTMLTableRowElement"),
        ("td th", "HTMLTableCellElement"),
        ("optgroup", "HTMLOptGroupElement"),
        ("datalist", "HTMLDataListElement"),
        ("img", "HTMLImageElement"),
        ("track", "HTMLTrackElement"),
        ("source", "HTMLSourceElement"),
        ("time", "HTMLTimeElement"),
        ("data", "HTMLDataElement"),
        ("progress", "HTMLProgressElement"),
        ("meter", "HTMLMeterElement"),
        ("slot", "HTMLSlotElement"),
        ("?", "HTMLUnknownElement"),
    ] {
        let members: fn(&mut Builder<'_>) = if tags == "track" {
            track_constants
        } else if tags == "slot" {
            super::shadow::slot_members
        } else {
            |_| {}
        };
        let interface = define(ctx, name, Some(&html_element), members)?;
        for tag in tags.split_whitespace() {
            extra_html.insert(tag, interface.proto.clone());
        }
    }
    for &(tags, name) in idl::HTML {
        let interface = define(ctx, name, Some(&html_element), |_| {})?;
        for tag in tags.split(' ') {
            extra_html.insert(tag, interface.proto.clone());
        }
    }
    let media = define(
        ctx,
        "HTMLMediaElement",
        Some(&html_element),
        media_constants,
    )?;
    for (tag, name) in [("audio", "HTMLAudioElement"), ("video", "HTMLVideoElement")] {
        extra_html.insert(tag, define(ctx, name, Some(&media), |_| {})?.proto);
    }
    extra_html.insert(
        "meta",
        define(
            ctx,
            "HTMLMetaElement",
            Some(&html_element),
            super::reflection::meta_members,
        )?
        .proto,
    );
    let script = define(
        ctx,
        "HTMLScriptElement",
        Some(&html_element),
        super::scripts::members,
    )?;
    let canvas = define(ctx, "HTMLCanvasElement", Some(&html_element), |_| {})?;
    let details = define(ctx, "HTMLDetailsElement", Some(&html_element), |_| {})?;
    let dialog = define(ctx, "HTMLDialogElement", Some(&html_element), |_| {})?;
    let style_element = define(ctx, "HTMLStyleElement", Some(&html_element), |_| {})?;
    let link = define(
        ctx,
        "HTMLLinkElement",
        Some(&html_element),
        super::scripts::link_members,
    )?;
    let iframe = define(
        ctx,
        "HTMLIFrameElement",
        Some(&html_element),
        super::windows::iframe_members,
    )?;
    let input = define(
        ctx,
        "HTMLInputElement",
        Some(&html_element),
        forms::input_members,
    )?;
    let textarea = define(
        ctx,
        "HTMLTextAreaElement",
        Some(&html_element),
        forms::textarea_members,
    )?;
    let select = define(
        ctx,
        "HTMLSelectElement",
        Some(&html_element),
        forms::select_members,
    )?;
    let option = define(
        ctx,
        "HTMLOptionElement",
        Some(&html_element),
        forms::option_members,
    )?;
    let fieldset = define(ctx, "HTMLFieldSetElement", Some(&html_element), |_| {})?;
    let output = define(ctx, "HTMLOutputElement", Some(&html_element), |_| {})?;
    let object = define(ctx, "HTMLObjectElement", Some(&html_element), |_| {})?;
    let button = define(ctx, "HTMLButtonElement", Some(&html_element), |_| {})?;
    let form = define(
        ctx,
        "HTMLFormElement",
        Some(&html_element),
        super::navigation::form_members,
    )?;
    super::navigation::install_request_submit(ctx, &form.proto)?;
    let text = define(ctx, "Text", Some(&character_data), |b| {
        tree::character::text_members(b);
        super::shadow::text_members(b);
    })?;
    let comment = define(ctx, "Comment", Some(&character_data), |_| {})?;
    let cdata_section = define(ctx, "CDATASection", Some(&text), |_| {})?;
    let processing_instruction = define(
        ctx,
        "ProcessingInstruction",
        Some(&character_data),
        tree::character::instruction_members,
    )?;
    let document = define(ctx, "Document", Some(&node), |b| {
        node::document_members(b);
        super::document::members(b);
        super::legacy::document_members(b);
        node::parent_members(b);
        super::navigation::document_members(b);
        super::storage::document_members(b);
        lookup::document_members(b);
        tree::document_members(b);
        event_handlers::handler_members(b);
        event_handlers::fullscreen_members(b);
    })?;
    let xml_document = define(ctx, "XMLDocument", Some(&document), |_| {})?;
    // An HTML document's prototype; its members are all on `Document.prototype`.
    let html_document = define(ctx, "HTMLDocument", Some(&document), |_| {})?;
    // The prototype of the global object (`window instanceof Window`); its members are own
    // properties of the global.
    let window = define(ctx, "Window", Some(&event_target), |_| {})?;
    let fragment = define(ctx, "DocumentFragment", Some(&node), |b| {
        node::parent_members(b);
        lookup::fragment_members(b);
    })?;
    let shadow_root = define(ctx, "ShadowRoot", Some(&fragment), |b| {
        super::shadow::root_members(b);
        markup::shadow_members(b);
        event_handlers::members(b, &["slotchange"], |_| true);
    })?;
    super::shadow::install(ctx);
    let template = define(ctx, "HTMLTemplateElement", Some(&html_element), |b| {
        super::getter(b, "content", tree::template_content);
        idl::members(b, "HTMLTemplateElement", tags_of("HTMLTemplateElement"));
    })?;
    let attributes = super::traversal::install(ctx, &element.proto, &document.proto)?;
    let doctype = define(ctx, "DocumentType", Some(&node), tree::child_node_members)?;
    let html_collection = define(
        ctx,
        "HTMLCollection",
        None,
        collections::html_collection_members,
    )?;
    let html_all_collection = define(
        ctx,
        "HTMLAllCollection",
        None,
        collections::html_all_collection_members,
    )?;
    let node_list = define(ctx, "NodeList", None, collections::node_list_members)?;
    let dom_string_list = define(ctx, "DOMStringList", None, super::string_list::members)?;
    let cssom = cssom::install(ctx)?;
    Ok(Protos {
        attributes,
        node: node.proto,
        element: element.proto,
        svg_element: svg_element.proto,
        mathml_element: mathml_element.proto,
        html_element: html_element.proto,
        extra_html,
        extra_svg,
        input: input.proto,
        textarea: textarea.proto,
        select: select.proto,
        option: option.proto,
        button: button.proto,
        fieldset: fieldset.proto,
        output: output.proto,
        object: object.proto,
        form: form.proto,
        script: script.proto,
        link: link.proto,
        style_element: style_element.proto,
        details: details.proto,
        dialog: dialog.proto,
        canvas: canvas.proto,
        iframe: iframe.proto,
        text: text.proto,
        comment: comment.proto,
        cdata_section: cdata_section.proto,
        processing_instruction: processing_instruction.proto,
        document: document.proto,
        xml_document: xml_document.proto,
        html_document: html_document.proto,
        window: window.proto,
        doctype: doctype.proto,
        fragment: fragment.proto,
        shadow_root: shadow_root.proto,
        template: template.proto,
        dom_exception,
        html_collection: html_collection.proto,
        html_all_collection: html_all_collection.proto,
        node_list: node_list.proto,
        dom_string_list: dom_string_list.proto,
        dom_rect: cssom.dom_rect,
        style_decl: cssom.style_decl,
        pseudo_element: pseudo_element.proto,
        event_target: event_target.proto,
        events: event_protos,
    })
}
