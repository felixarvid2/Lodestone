//! The Lodestone document object model.
//!
//! Nodes live in an arena owned by [`Document`] and are addressed by [`NodeId`], a slot index plus
//! a generation. A node removed from the tree stays in the arena (detached) and can be
//! re-inserted, until [`Document::collect`] frees the detached subtree: nobody pinned it and it is
//! not reachable from the document. Freeing bumps the slot's generation and puts the slot on a
//! free list, so a stale id is detected ([`Document::get`] returns `None`) instead of naming
//! whatever node reuses the slot. See `docs/design/INVALIDATION_AND_NODE_IDS.md`.
//!
//! HTML element and attribute names are stored lower-cased; elements in the SVG
//! and MathML namespaces keep the case the parser adjusted them to, and their
//! attributes may carry a namespace prefix (`xlink`, `xml`, `xmlns`).

mod aria;
mod attribute_handles;
pub use aria::MAX_ARIA_REFERENCES;
pub use attribute_handles::AttributeHandle;
pub mod canvas;
pub mod custom;
pub mod date_fields;
mod layers;
mod name_filter;
mod named;
mod node_map;
pub mod validation;
pub use layers::{InvokerTarget, Layer};
pub mod forms;
pub mod numeric;
mod observations;
pub mod positions;
mod shadow;
mod stamps;
mod style_sheets;
pub use name_filter::NameFilter;
pub use node_map::{NodeHasher, NodeHashing, NodeMap, NodeSet};
pub use observations::Observation;
pub use shadow::{
    FlatChildren, FlatDescendants, MAX_SHADOW_SHEET_BYTES, MAX_SHADOW_SHEETS, ShadowInit,
};
pub use stamps::Epoch;
pub use style_sheets::{
    MAX_STYLE_RULE_BYTES, MAX_STYLE_RULE_TOTAL_BYTES, MAX_STYLE_RULES, StyleRulesError,
};

use std::collections::{HashMap, HashSet};
use std::fmt;

/// The id of a node of a [`Document`]: its arena slot and the slot's generation. A slot is reused
/// after its node was freed by [`Document::collect`], with a new generation, so an id that
/// outlived its node never names the node that took its place.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct NodeId {
    index: u32,
    generation: u32,
}

impl NodeId {
    /// Position of the node's slot in the arena. Useful for side tables (`Vec<T>` indexed by
    /// node); such a table must also store [`NodeId::generation`] (or the whole id) next to the
    /// entry, because the slot is reused after the node is freed.
    pub fn index(self) -> usize {
        self.index as usize
    }

    /// The generation of the slot this id was made for.
    pub fn generation(self) -> u32 {
        self.generation
    }

    /// An id that names no node of any document: the `n`th alias an embedder hands out for
    /// something that sits beside the nodes in a table keyed by them (a scroll container of
    /// a nested document, say). Its generation is one no slot reaches in practice.
    pub fn alias(n: u32) -> NodeId {
        NodeId {
            index: n,
            generation: u32::MAX,
        }
    }

    /// Whether this id was made by [`NodeId::alias`].
    pub fn is_alias(self) -> bool {
        self.generation == u32::MAX
    }
}

impl fmt::Debug for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.generation == 0 {
            write!(f, "#{}", self.index)
        } else {
            write!(f, "#{}g{}", self.index, self.generation)
        }
    }
}

/// The namespace of an element (WHATWG HTML section 13.1.2).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Namespace {
    /// The HTML namespace.
    #[default]
    Html,
    /// The SVG namespace.
    Svg,
    /// The MathML namespace.
    MathMl,
    /// Inert XML DOM nodes preserve the qualified name and xmlns declarations.
    Xml,
}

/// One attribute of an element. `name` is the local name (lower-case for HTML
/// attributes and for the names the parser adjusts); `prefix` is the namespace
/// prefix of an XML attribute (`xlink`, `xml` or `xmlns`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub prefix: Option<String>,
    pub name: String,
    pub value: String,
    /// The namespace from the XML parser or supplied by script (`setAttributeNS`) when
    /// not implicit. The engine's own lookups ([`ElementData::attr`]) never see such
    /// an attribute under its bare name.
    pub namespace: Option<Box<str>>,
    /// Script wrote this `style` attribute through the element's `style` object, which a
    /// Content Security Policy does not restrict (see [`Document::style_attribute`]).
    pub from_cssom: bool,
}

impl Attribute {
    /// An attribute without a namespace prefix; the name is lower-cased.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        let mut name = name.into();
        name.make_ascii_lowercase();
        Attribute {
            prefix: None,
            name,
            value: value.into(),
            namespace: None,
            from_cssom: false,
        }
    }

    /// An attribute whose name the parser already adjusted: no case change.
    pub fn adjusted(prefix: Option<&str>, name: &str, value: impl Into<String>) -> Self {
        Attribute {
            prefix: prefix.map(str::to_string),
            name: name.to_string(),
            value: value.into(),
            namespace: None,
            from_cssom: false,
        }
    }

    /// `prefix:name` (or `name` without a prefix), the qualified name in
    /// XML serialization.
    pub fn qualified_name(&self) -> String {
        match &self.prefix {
            Some(p) => format!("{p}:{}", self.name),
            None => self.name.clone(),
        }
    }

    /// True if `name` (which may be a qualified name such as `xlink:href`)
    /// names this attribute, ASCII case-insensitively.
    pub fn matches(&self, name: &str) -> bool {
        match &self.prefix {
            Some(p) => {
                // Byte-wise: `name` may hold non-ASCII text, so it must not
                // be sliced at the prefix length.
                let n = name.as_bytes();
                n.len() == p.len() + 1 + self.name.len()
                    && n[p.len()] == b':'
                    && n[..p.len()].eq_ignore_ascii_case(p.as_bytes())
                    && n[p.len() + 1..].eq_ignore_ascii_case(self.name.as_bytes())
            }
            // Most lookups ask for a name that is not there: its length tells first.
            None => {
                self.name.len() == name.len()
                    && self.is_plain()
                    && self.name.eq_ignore_ascii_case(name)
            }
        }
    }

    /// True if the attribute is in no namespace.
    pub fn is_plain(&self) -> bool {
        self.prefix.is_none() && self.namespace.is_none()
    }

    fn matches_dom(&self, namespace: Namespace, name: &str) -> bool {
        if namespace == Namespace::Html {
            return self.matches(name)
                || (self.prefix.is_none() && self.name.eq_ignore_ascii_case(name));
        }
        match &self.prefix {
            Some(p) => {
                name.strip_prefix(p.as_str())
                    .and_then(|s| s.strip_prefix(':'))
                    == Some(self.name.as_str())
            }
            None => self.name == name,
        }
    }

    /// Whether two attributes have the same qualified name (case-insensitive).
    pub fn same_name(&self, other: &Attribute) -> bool {
        match (&self.prefix, &other.prefix) {
            (Some(a), Some(b)) => {
                a.eq_ignore_ascii_case(b) && self.name.eq_ignore_ascii_case(&other.name)
            }
            (None, None) => {
                self.namespace == other.namespace && self.name.eq_ignore_ascii_case(&other.name)
            }
            _ => false,
        }
    }
}

/// Which existing attribute a write replaces.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lookup {
    /// The one in no namespace, ASCII case-insensitively.
    Folded,
    /// The first with the qualified name.
    Qualified,
    /// The one in no namespace, with the case rules of `Qualified`.
    Plain,
}

/// Data carried by an element node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementData {
    /// The element's namespace.
    pub namespace: Namespace,
    /// Local name, e.g. `"div"`, lower-case for HTML elements.
    pub name: String,
    /// Attributes in source order, without duplicates (first one wins, as in HTML).
    pub attrs: Vec<Attribute>,
    /// The element's is value (DOM §4.9): the custom element name passed to
    /// `createElement()` or the parser's `is` attribute, kept apart from the
    /// attribute list. `Some("")` is distinct from `None`.
    pub is: Option<String>,
}

impl ElementData {
    /// An HTML element: the name is lower-cased.
    pub fn new(name: impl Into<String>, attrs: Vec<Attribute>) -> Self {
        Self::new_in(Namespace::Html, name, attrs)
    }

    /// An element in `namespace`. HTML names are lower-cased; foreign names
    /// keep their case (the parser already adjusted SVG tag names).
    pub fn new_in(namespace: Namespace, name: impl Into<String>, attrs: Vec<Attribute>) -> Self {
        Self::new_in_with_is(namespace, name, attrs, None)
    }

    /// An element in `namespace` with an is value.
    pub fn new_in_with_is(
        namespace: Namespace,
        name: impl Into<String>,
        attrs: Vec<Attribute>,
        is: Option<String>,
    ) -> Self {
        let same = |b: &Attribute, a: &Attribute| {
            if namespace == Namespace::Html {
                b.same_name(a)
            } else {
                b.prefix == a.prefix && b.name == a.name && b.namespace == a.namespace
            }
        };
        let mut attrs = attrs;
        // Stays where it is when there is nothing to leave out.
        let mut i = 1;
        while i < attrs.len() {
            if attrs[..i].iter().any(|b| same(b, &attrs[i])) {
                attrs.remove(i);
            } else {
                i += 1;
            }
        }
        let mut name = name.into();
        if namespace == Namespace::Html {
            name.make_ascii_lowercase();
        }
        ElementData {
            namespace,
            name,
            attrs,
            is,
        }
    }

    /// Value of the attribute `name` (case-insensitive; `name` may be a
    /// qualified name such as `xlink:href`).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.matches(name))
            .map(|a| a.value.as_str())
    }

    /// DOM lookup by qualified name. HTML elements fold ASCII case, while
    /// XML and foreign elements preserve the spelling supplied by the parser.
    pub fn qualified_attribute(&self, name: &str) -> Option<&Attribute> {
        self.attrs
            .iter()
            .find(|a| a.matches_dom(self.namespace, name))
    }

    /// Sets or replaces an unqualified attribute (lower-cased name).
    pub fn set_attr(&mut self, name: &str, value: impl Into<String>) {
        let attr = Attribute::new(name, value);
        match self.attrs.iter_mut().find(|a| a.same_name(&attr)) {
            Some(a) => a.value = attr.value,
            None => self.attrs.push(attr),
        }
    }

    /// The `id` attribute, if present and non-empty.
    pub fn id(&self) -> Option<&str> {
        self.attr("id").filter(|s| !s.is_empty())
    }

    /// The whitespace-separated tokens of the `class` attribute.
    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.attr("class").unwrap_or("").split_ascii_whitespace()
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.attr("class").is_some_and(|names| {
            names.len() >= class.len() && names.split_ascii_whitespace().any(|c| c == class)
        })
    }
}

/// What a node is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeData {
    Document,
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
    },
    Element(ElementData),
    Text(String),
    Comment(String),
    /// A processing instruction (`<?target data?>`). `target` keeps its case.
    ProcessingInstruction {
        target: String,
        data: String,
    },
    /// The contents of a `template` element: a separate fragment that holds
    /// the template's children (WHATWG HTML "template contents"). It is the
    /// only child of its `template` element.
    TemplateContents,
    /// The root of a shadow tree: the first child of its host (see the `shadow` module).
    ShadowRoot(ShadowInit),
}

/// A node and its tree links.
#[derive(Clone, Debug)]
pub struct Node {
    /// Generation of the slot; bumped when the node is freed.
    generation: u32,
    /// False for a freed slot (its data is gone, its links are cleared).
    live: bool,
    /// Of `data`: see [`Document::names_of`].
    names: NameFilter,
    data: NodeData,
    parent: Option<NodeId>,
    first_child: Option<NodeId>,
    last_child: Option<NodeId>,
    prev_sibling: Option<NodeId>,
    next_sibling: Option<NodeId>,
}

impl Node {
    /// What this node is.
    pub fn data(&self) -> &NodeData {
        &self.data
    }

    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }
    pub fn first_child(&self) -> Option<NodeId> {
        self.first_child
    }
    pub fn last_child(&self) -> Option<NodeId> {
        self.last_child
    }
    pub fn prev_sibling(&self) -> Option<NodeId> {
        self.prev_sibling
    }
    pub fn next_sibling(&self) -> Option<NodeId> {
        self.next_sibling
    }
}

/// Errors from tree mutation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DomError {
    /// The operation would make a node its own ancestor.
    HierarchyRequest,
    /// The reference node is not a child of the given parent.
    NotFound,
    /// The document node cannot be inserted anywhere.
    InvalidNode,
}

impl fmt::Display for DomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DomError::HierarchyRequest => "insertion would create a cycle",
            DomError::NotFound => "reference node is not a child of the parent",
            DomError::InvalidNode => "the document node cannot be inserted",
        })
    }
}

impl std::error::Error for DomError {}

/// Which interaction states of an element a [`Mutation::State`] is about.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct States(u8);

impl States {
    pub const HOVER: States = States(1);
    pub const ACTIVE: States = States(2);
    /// `:focus`, `:focus-visible` and `:focus-within`.
    pub const FOCUS: States = States(4);
    /// `:target` and `:target-within`.
    pub const TARGET: States = States(8);
    /// The caret or the selection of a control: no selector reads it.
    pub const CARET: States = States(16);
    /// Any other, such as `:checked`, `:valid` and `:defined`.
    pub const OTHER: States = States(32);

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn contains(self, other: States) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn intersects(self, other: States) -> bool {
        self.0 & other.0 != 0
    }
}

impl std::ops::BitOrAssign for States {
    fn bitor_assign(&mut self, other: States) {
        self.0 |= other.0;
    }
}

/// One recorded change to a document's tree or data, see [`Document::take_mutations`].
///
/// Records name nodes, not rules: deciding what a change invalidates is the consumer's job
/// (`lodestone` maps them to dirty bits). Ids are the arena ids the mutation methods were given.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mutation {
    /// The range that is edited or a custom highlight changed: only what is painted over the
    /// boxes depends on them.
    Editing {
        node: NodeId,
    },
    /// `designMode` changed, and with it what `:read-write` matches everywhere.
    DesignMode {
        node: NodeId,
    },
    /// Script changed font set membership or requested a font.
    Fonts {
        node: NodeId,
    },
    /// A change to the author sheets adopted by this document or by a shadow root, or to its
    /// registered properties.
    Sheets {
        node: NodeId,
    },
    /// The Web Animations of an element changed.
    Motion {
        node: NodeId,
    },
    /// The document's SMIL animation clock moved or was paused (see [`Document::set_smil_time`]
    /// and [`Document::set_smil_paused`]).
    Smil {
        node: NodeId,
    },
    /// The pixels of the canvas `node` changed.
    Canvas {
        node: NodeId,
    },
    TopLayer {
        node: NodeId,
    },
    /// An attribute of the element `node` was set (to a different value), added or removed.
    /// `name` is the attribute's local name as passed to the mutation method, lower-cased.
    Attribute {
        node: NodeId,
        name: String,
    },
    /// The character data of the text or comment node `node` changed.
    Text {
        node: NodeId,
    },
    /// The interaction state of the element `node` (`:hover`, `:active`, the focus pseudo-classes
    /// or the document's `:target`, see [`Document::set_hover`], [`Document::set_focus`],
    /// [`Document::set_target`]) changed. Also logged for the ancestors of a `:hover`, `:active`,
    /// `:focus` or `:target` element whose subtree is moved or detached: the chain of ancestors
    /// that match those pseudo-classes changes.
    State {
        node: NodeId,
        /// Which of them can have changed.
        what: States,
    },
    /// `added` were inserted into, and `removed` were taken out of, the children of `parent`.
    /// Moving a node produces one record for the old parent and one for the new one.
    Children {
        parent: NodeId,
        added: Vec<NodeId>,
        removed: Vec<NodeId>,
        /// Where elements were taken out: for each of them the next element after it then, or
        /// `None` after the last. Nothing for other nodes.
        gaps: Vec<Option<NodeId>>,
    },
}

/// What [`Document::take_mutations`] returns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MutationBatch {
    /// The records in the order the changes happened. Empty when `overflowed`.
    pub records: Vec<Mutation>,
    /// Too many different changes piled up since the last take (see
    /// [`Document::mutation_log_cap`]): the log was dropped and the consumer must treat the whole
    /// document as changed.
    pub overflowed: bool,
}

/// Whether an element is an image, or can be in one or choose one.
pub fn shows_images(e: &ElementData) -> bool {
    e.namespace == Namespace::Svg
        || matches!(
            e.name.as_str(),
            "img" | "svg" | "picture" | "source" | "video"
        )
}

/// See [`Document::may_have_handlers`].
const MAX_HANDLER_NAMES: usize = 64;

/// Whether the `style` attribute has `cq` in it, in any case.
fn style_has_cq(element: &ElementData) -> bool {
    element.attr("style").is_some_and(|s| {
        let pairs = s.as_bytes().windows(2);
        pairs.into_iter().any(|w| w.eq_ignore_ascii_case(b"cq"))
    })
}

/// Smallest length of the garbage candidate list that triggers pruning it.
const MIN_CANDIDATE_PRUNE: usize = 1024;

/// Fewest records the log keeps before it is compacted.
pub const MIN_MUTATION_LOG_CAP: usize = 8192;

/// How many times [`Document::mutation_log_cap`] a compacted log may hold before it collapses to
/// "everything changed".
pub const MAX_LOG_CAPS: usize = 4;

#[derive(Clone, Debug, Default)]
struct MutationLog {
    observations: Option<Box<observations::ObservationLog>>,
    enabled: bool,
    records: Vec<Mutation>,
    /// How much `records` held after it was last compacted, as counted by [`log_size`].
    compacted: usize,
    overflowed: bool,
}

/// How much `records` hold: one for each and for each node they list.
fn log_size(records: &[Mutation]) -> usize {
    let nodes = |m: &Mutation| match m {
        Mutation::Children { added, removed, .. } => added.len() + removed.len(),
        _ => 0,
    };
    records.iter().map(|m| 1 + nodes(m)).sum()
}

/// A bounded Web Animations input. Only the style engine interprets declarations.
/// This is separate from the element's attributes and from author stylesheets.
#[derive(Clone, Debug, PartialEq)]
pub struct WebAnimation {
    pub id: u32,
    pub revision: u32,
    pub css: Option<(String, usize)>,
    pub time: f64,
    pub rate: f64,
    pub paused: bool,
    pub cancelled: bool,
    /// Readback: the animation's timeline is null (a CSS transition's timeline cleared).
    pub timeline_null: bool,
    pub delay: f64,
    pub duration: f64,
    pub iterations: f64,
    pub iteration_start: f64,
    pub direction: String,
    pub fill: String,
    pub easing: String,
    pub frames: Vec<(f32, String)>,
    pub default_op: u8,
    pub iteration_accumulate: bool,
    pub composition: Vec<(f32, u8)>,
    pub end_delay: f64,
    pub edited: bool,
    pub transition: bool,
    /// Readback only: a scroll or view timeline drives it, not the clock.
    pub scroll: bool,
    /// The generated box a CSS animation targets (`"::before"` and so on), empty for the
    /// element itself.
    pub pseudo: String,
    /// Readback only: offset, property name, computed value, easing.
    pub computed: Vec<(f32, String, String, String)>,
}
impl Document {
    /// The current time of the document's SMIL animation clock, in seconds. The clock only
    /// moves when [`Document::set_smil_time`] is called; it does not advance on its own.
    pub fn smil_time(&self) -> f64 {
        self.smil_time
    }

    /// Sets the document's SMIL animation clock to `seconds`, clamped to `0..=1e9`. A
    /// non-finite value is ignored. A changed clock is a mutation, so styles and inline SVG
    /// drawings that sample animated attributes are recomputed.
    pub fn set_smil_time(&mut self, seconds: f64) {
        if seconds.is_finite() {
            let clamped = seconds.clamp(0.0, 1e9);
            if clamped != self.smil_time {
                self.smil_time = clamped;
                self.record(Mutation::Smil { node: self.root() });
            }
        }
    }

    /// Whether the document's SMIL animation clock is paused. Since the clock never advances on
    /// its own, this is the state scripts get and set, not a change in how sampling behaves.
    pub fn smil_paused(&self) -> bool {
        self.smil_paused
    }

    /// Records whether the document's SMIL animation clock is paused. A change is a mutation,
    /// like a move of the clock (see [`Document::set_smil_time`]).
    pub fn set_smil_paused(&mut self, paused: bool) {
        if paused != self.smil_paused {
            self.smil_paused = paused;
            self.record(Mutation::Smil { node: self.root() });
        }
    }

    pub fn web_animations(&self, id: NodeId) -> &[WebAnimation] {
        self.motion.get(&id).map_or(&[], Vec::as_slice)
    }
    /// Keep the effect input independent of mutation observers. A changed input
    /// requires a fresh style, including after its old target was detached.
    pub fn set_web_animation(&mut self, el: NodeId, id: u32, value: Option<WebAnimation>) -> bool {
        if self.element(el).is_none() {
            return false;
        }
        if let Some(v) = &value {
            if v.frames.len() > 128
                || v.frames.iter().map(|(_, s)| s.len()).sum::<usize>() > MAX_WEB_ANIMATION_BYTES
            {
                return false;
            }
            let own = self.web_animations(el);
            if !own.iter().any(|a| a.id == id)
                && (own.len() >= 32
                    || self.motion.values().map(Vec::len).sum::<usize>() >= MAX_WEB_ANIMATIONS)
            {
                return false;
            }
        }
        if let Some(value) = value {
            let list = self.motion.entry(el).or_default();
            if let Some(a) = list.iter_mut().find(|a| a.id == id) {
                *a = value;
            } else {
                list.push(value);
            }
        } else if let Some(list) = self.motion.get_mut(&el) {
            list.retain(|a| a.id != id);
            if list.is_empty() {
                self.motion.remove(&el);
            }
        } else {
            return true;
        }
        self.record(Mutation::Motion { node: el });
        true
    }
}

/// What moves the focus (see [`Document::focus_by`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusBy {
    Pointer,
    Keyboard,
    /// `focus()`, with its `focusVisible` option, or `autofocus`.
    Script(Option<bool>),
}

/// A document: the arena of nodes plus its root (the document node).
#[derive(Clone, Debug)]
pub struct Document {
    nodes: Vec<Node>,
    /// Indices of freed slots that can be reused, most recently freed last.
    free: Vec<u32>,
    /// Number of live nodes (`nodes.len()` minus the freed and retired slots).
    live: usize,
    /// Roots of detached components that may be garbage: nodes created or detached since the
    /// last collection (and the pinned ones that survived it). Entries that were attached again
    /// or freed are skipped; the list is pruned when it outgrows the arena.
    candidates: Vec<NodeId>,
    /// Prune `candidates` when it reaches this length.
    prune_at: usize,
    /// Counted pins, see [`Document::pin`].
    pins: NodeMap<u32>,
    // Weak ids in creation order. Never root an image merely to load it.
    script_images: Vec<NodeId>,
    // Only namespace-aware XML nodes use this table. Keep HTML arena slots
    // the same size even when no XML has ever been created.
    xml_namespaces: NodeMap<Box<str>>,
    canvases: NodeMap<canvas::Canvas>,
    /// The `Text` nodes that are CDATA sections. Only XML documents and script make them, so
    /// they are kept beside the arena: text nodes are many and stay as they are.
    cdata_sections: NodeMap<()>,
    /// Exact UTF-16 data of text, comment and processing-instruction nodes whose data has
    /// unpaired surrogates. Their [`NodeData`] string keeps the UTF-8 view the engine uses
    /// (each unpaired surrogate is U+FFFD); nodes without one pay nothing here.
    character_data_utf16: NodeMap<Box<[u16]>>,
    validation: validation::Registry,
    edit_range: Option<positions::PositionHandle>,
    highlights: Vec<(std::sync::Arc<str>, positions::HighlightRange)>,
    design_mode: bool,
    /// The name of the encoding it was read in; `None` is UTF-8.
    charset: Option<&'static str>,
    tree_revision: u64,
    stamps: stamps::Stamps,
    canvas_epochs: NodeMap<u32>,
    layers: Vec<(NodeId, Layer)>,
    invoker_targets: HashMap<(NodeId, InvokerTarget), NodeId>,
    aria: aria::References,
    attribute_handles: attribute_handles::Handles,
    details_toggles: Vec<(NodeId, bool)>,
    custom: Option<Box<custom::Registry>>,
    shadows: shadow::Trees,
    positions: positions::Positions,
    log: MutationLog,
    /// The innermost element under the pointer; it and its ancestors match `:hover`.
    hover: Option<NodeId>,
    /// The innermost element being pressed; it and its ancestors match `:active`.
    active: Option<NodeId>,
    /// The document's fragment target: it matches `:target`, and it and its ancestors match
    /// `:target-within`.
    target: Option<NodeId>,
    /// The focused element (`:focus`; it and its ancestors match `:focus-within`).
    focus: Option<NodeId>,
    /// Focus came from the keyboard, so the focused element matches `:focus-visible`.
    focus_visible: bool,
    /// Whether the last element that got the focus otherwise than from a script got it from a
    /// pointer, with no key since.
    pointer_focus: bool,
    /// What the user (or the embedder) changed in form controls, shadowing the content
    /// attributes; see [`forms::FormState`].
    form: forms::FormState,
    /// A Content Security Policy forbids inline styles: `style` attributes are not applied.
    inline_styles_blocked: bool,
    motion: NodeMap<Vec<WebAnimation>>,
    /// The document's SMIL animation clock: current time in seconds and whether it is paused
    /// (see `lode_css::animated_attribute`).
    smil_time: f64,
    smil_paused: bool,
    named: named::NameIndex,
    registered_properties: Vec<(String, String)>,
    adopted_styles: Vec<String>,
    /// The sheets of `<style>` elements that script has seen.
    style_sheets: NodeMap<style_sheets::StyleSheet>,
    /// How many of them there have been.
    style_sheet_stamps: u64,
    quirks_mode: bool,
    limited_quirks: bool,
    /// Whether there ever was a `<base>` in the document.
    had_base: bool,
    /// Whether there ever was an element that [`shows_images`] holds for.
    had_images: bool,
    /// Whether a `style` attribute ever had `cq` in it.
    had_cq: bool,
    /// Whether the document ever had an SVG `<animate>` or `<set>` element.
    had_smil: bool,
    /// The names in lower case, without a prefix, of the attributes from `on` that elements ever
    /// had, when they are at most [`MAX_HANDLER_NAMES`]; more are not told apart.
    had_handlers: Vec<String>,
    /// Where the HTML parser saw the values of some attributes start in the document's source
    /// (see [`Document::note_attribute_start`]), per element.
    attribute_starts: NodeMap<Vec<AttributeStart>>,
    /// Entries in `attribute_starts` (at most [`MAX_ATTRIBUTE_STARTS`]).
    attribute_start_count: usize,
}

/// Most effects of `Element.animate()` in a document.
const MAX_WEB_ANIMATIONS: usize = 4096;
/// Most bytes of the keyframes of one such effect, as declarations.
pub const MAX_WEB_ANIMATION_BYTES: usize = 1 << 20;
/// Most attribute value positions a document keeps ([`Document::note_attribute_start`]).
pub const MAX_ATTRIBUTE_STARTS: usize = 1 << 16;

/// The source position of a parsed attribute's value, with the value the parser saw.
#[derive(Clone, Debug)]
struct AttributeStart {
    name: Box<str>,
    value: Box<str>,
    line: u32,
    column: u32,
}

/// The UTF-8 view of UTF-16 code units, with U+FFFD for each unpaired surrogate, and whether
/// there was one.
fn decode_utf16_view(units: &[u16]) -> (String, bool) {
    let mut text = String::with_capacity(units.len());
    let mut lone = false;
    for unit in char::decode_utf16(units.iter().copied()) {
        match unit {
            Ok(c) => text.push(c),
            Err(_) => {
                lone = true;
                text.push(char::REPLACEMENT_CHARACTER);
            }
        }
    }
    (text, lone)
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    /// A new document containing only the document node.
    pub fn new() -> Self {
        Document {
            nodes: vec![Self::raw(NodeData::Document, 0)],
            free: Vec::new(),
            live: 1,
            candidates: Vec::new(),
            prune_at: MIN_CANDIDATE_PRUNE,
            pins: NodeMap::default(),
            script_images: Vec::new(),
            xml_namespaces: NodeMap::default(),
            canvases: NodeMap::default(),
            cdata_sections: NodeMap::default(),
            character_data_utf16: NodeMap::default(),
            validation: Default::default(),
            edit_range: None,
            highlights: vec![],
            design_mode: false,
            charset: None,
            tree_revision: 0,
            stamps: Default::default(),
            canvas_epochs: NodeMap::default(),
            layers: vec![],
            invoker_targets: HashMap::new(),
            aria: aria::References::default(),
            attribute_handles: attribute_handles::Handles::default(),
            details_toggles: vec![],
            custom: None,
            shadows: Default::default(),
            positions: Default::default(),
            log: MutationLog::default(),
            hover: None,
            active: None,
            target: None,
            focus: None,
            focus_visible: false,
            pointer_focus: false,
            form: forms::FormState::default(),
            inline_styles_blocked: false,
            motion: NodeMap::default(),
            smil_time: 0.0,
            smil_paused: false,
            named: named::NameIndex::default(),
            registered_properties: Vec::new(),
            adopted_styles: Vec::new(),
            style_sheets: NodeMap::default(),
            style_sheet_stamps: 0,
            quirks_mode: false,
            limited_quirks: false,
            had_base: false,
            had_images: false,
            had_cq: false,
            had_smil: false,
            had_handlers: Vec::new(),
            attribute_starts: NodeMap::default(),
            attribute_start_count: 0,
        }
    }

    /// Records that the value of the unprefixed attribute `name` of the element `id`, `value`
    /// when the parser saw it, starts at `line` and `column` (1-based, in characters) of the
    /// document's source. The HTML document parser calls this for the elements it creates
    /// from a start tag's own attributes; nothing else does, so attributes from fragments,
    /// clones or script have no position. Ignored past [`MAX_ATTRIBUTE_STARTS`] entries.
    pub fn note_attribute_start(
        &mut self,
        id: NodeId,
        name: &str,
        value: &str,
        line: u32,
        column: u32,
    ) {
        if self.attribute_start_count >= MAX_ATTRIBUTE_STARTS || self.element(id).is_none() {
            return;
        }
        let entries = self.attribute_starts.entry(id).or_default();
        if entries.iter().any(|e| &*e.name == name) {
            return;
        }
        entries.push(AttributeStart {
            name: name.into(),
            value: value.into(),
            line,
            column,
        });
        self.attribute_start_count += 1;
    }

    /// Where the value of the unprefixed attribute `name` of the element `id` starts in the
    /// document's source ([`Document::note_attribute_start`]), as `(line, column)`: only while
    /// the element's attribute still has the value the parser saw and was not written since.
    pub fn attribute_start(&self, id: NodeId, name: &str) -> Option<(u32, u32)> {
        let entry = self
            .attribute_starts
            .get(&id)?
            .iter()
            .find(|e| &*e.name == name)?;
        let current = self
            .element(id)?
            .attrs
            .iter()
            .find(|a| a.is_plain() && a.name == name)?;
        (current.value == *entry.value).then_some((entry.line, entry.column))
    }

    /// Forgets the source position of `id`'s attribute `name` (ASCII case-insensitive): it was
    /// written or removed.
    fn forget_attribute_start(&mut self, id: NodeId, name: &str) {
        if let Some(entries) = self.attribute_starts.get_mut(&id) {
            let before = entries.len();
            entries.retain(|e| !e.name.eq_ignore_ascii_case(name));
            self.attribute_start_count -= before - entries.len();
            if entries.is_empty() {
                self.attribute_starts.remove(&id);
            }
        }
    }

    /// HTML parser mode. Removing a doctype later does not change it.
    pub fn quirks_mode(&self) -> bool {
        self.quirks_mode
    }
    pub fn set_quirks_mode(&mut self, quirks: bool) {
        self.quirks_mode = quirks
    }

    /// Whether the lines of the document are laid out by the line height quirk
    /// (<https://quirks.spec.whatwg.org/#the-line-height-calculation-quirk>), which holds in
    /// limited-quirks mode too.
    pub fn line_height_quirk(&self) -> bool {
        self.quirks_mode || self.limited_quirks
    }
    pub fn set_limited_quirks(&mut self, limited: bool) {
        self.limited_quirks = limited
    }

    /// The `style` attribute of `e` as far as it counts for styling: `None` if
    /// [`Document::inline_styles_blocked`] is set and it did not come from the CSSOM.
    pub fn style_attribute<'a>(&self, e: &'a ElementData) -> Option<&'a str> {
        let a = e.attrs.iter().find(|a| a.matches("style"))?;
        (!self.inline_styles_blocked || a.from_cssom).then_some(a.value.as_str())
    }

    /// Sets the `style` attribute as the element's `style` object does.
    pub fn set_cssom_style(&mut self, id: NodeId, css: impl Into<String>) -> bool {
        self.write_attribute(id, "style", css.into(), Lookup::Plain, true)
    }

    /// Whether `style` attributes are ignored by styling, other than those the CSSOM wrote (a
    /// Content Security Policy without `'unsafe-inline'`). Not a DOM mutation: the attributes
    /// stay readable.
    pub fn inline_styles_blocked(&self) -> bool {
        self.inline_styles_blocked
    }

    /// Sets [`Document::inline_styles_blocked`]; the caller restyles.
    pub fn set_inline_styles_blocked(&mut self, blocked: bool) {
        self.inline_styles_blocked = blocked;
    }

    fn raw(data: NodeData, generation: u32) -> Node {
        Node {
            generation,
            live: true,
            names: NameFilter::of(&data),
            data,
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
        }
    }

    /// The document node.
    pub fn root(&self) -> NodeId {
        NodeId {
            index: 0,
            generation: 0,
        }
    }

    /// Number of slots in the arena (live, free and retired). Valid indices are `0..len()`; a
    /// side table indexed by [`NodeId::index`] needs this many entries. Bounded by the largest
    /// number of nodes that existed at once (see [`Document::collect`]).
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Number of live nodes (attached or detached, not yet freed).
    pub fn live_count(&self) -> usize {
        self.live
    }

    /// Number of freed slots waiting to be reused (at most [`Document::len`]).
    pub fn free_slots(&self) -> usize {
        self.free.len()
    }

    /// Always false: a document has at least its document node.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The node `id`. Panics if `id` is stale (its node was freed) or from another document: for
    /// pipeline code that derived the id from the tree in the same pass. Whatever holds an id
    /// across mutations uses [`Document::get`].
    #[inline]
    pub fn node(&self, id: NodeId) -> &Node {
        match self.get(id) {
            Some(n) => n,
            None => stale_node(id),
        }
    }

    /// The node `id`, or `None` if it is stale (the node was freed, even if its slot holds
    /// another node now) or out of range for this document. An id of another document that has
    /// a node of the same generation at that slot is not detected: do not mix documents.
    #[inline]
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes
            .get(id.index())
            .filter(|n| n.live && n.generation == id.generation)
    }

    fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes
            .get_mut(id.index())
            .filter(|n| n.live && n.generation == id.generation)
    }

    /// Whether `id` names a live node of this document.
    pub fn contains(&self, id: NodeId) -> bool {
        self.get(id).is_some()
    }

    /// The id of the live node in arena slot `index`, if there is one (for embedders that keep
    /// bare indices; ids are better).
    pub fn id_at(&self, index: usize) -> Option<NodeId> {
        let n = self.nodes.get(index).filter(|n| n.live)?;
        Some(NodeId {
            index: u32::try_from(index).ok()?,
            generation: n.generation,
        })
    }

    /// The data of node `id`; panics on a stale id like [`Document::node`].
    #[inline]
    pub fn data(&self, id: NodeId) -> &NodeData {
        &self.node(id).data
    }

    // ---- interaction state ----

    /// The element the pointer is over (it and its ancestors match `:hover`).
    pub fn hover(&self) -> Option<NodeId> {
        self.hover
    }

    /// The element being pressed (it and its ancestors match `:active`).
    pub fn active(&self) -> Option<NodeId> {
        self.active
    }

    /// Sets the `:hover` target. Returns whether it changed; every element whose `:hover` state
    /// changed (the symmetric difference of the old and new ancestor chains) is logged as
    /// [`Mutation::State`].
    pub fn set_hover(&mut self, node: Option<NodeId>) -> bool {
        let old = std::mem::replace(&mut self.hover, node);
        self.log_state_change(old, node, States::HOVER)
    }

    /// Sets the `:active` target, like [`Document::set_hover`].
    pub fn set_active(&mut self, node: Option<NodeId>) -> bool {
        let old = std::mem::replace(&mut self.active, node);
        self.log_state_change(old, node, States::ACTIVE)
    }

    /// The document's target element: the one the URL fragment names. It matches `:target`, and
    /// it and its ancestors match `:target-within`.
    pub fn target(&self) -> Option<NodeId> {
        self.target
    }

    /// Sets the target element (the fragment's indicated element, or `None` when the fragment
    /// names nothing). Returns whether it changed; every element whose `:target` or
    /// `:target-within` state changed (the symmetric difference of the old and new ancestor
    /// chains) is logged as [`Mutation::State`], like [`Document::set_hover`].
    pub fn set_target(&mut self, node: Option<NodeId>) -> bool {
        let old = std::mem::replace(&mut self.target, node);
        self.log_state_change(old, node, States::TARGET)
    }

    /// The focused element (`:focus`; it and its ancestors match `:focus-within`).
    pub fn focus(&self) -> Option<NodeId> {
        self.focus
    }

    /// Whether the focused element matches `:focus-visible` (see [`Document::focus_by`]).
    pub fn focus_visible(&self) -> bool {
        self.focus_visible
    }

    /// Focuses `node` and decides whether it shows that (`:focus-visible`), as Chromium does: what
    /// takes text always does, other elements unless a pointer focused them, and one that a script
    /// focuses unless a pointer focused the one before. Returns as [`Document::set_focus`].
    pub fn focus_by(&mut self, node: Option<NodeId>, by: FocusBy) -> bool {
        if node.is_some_and(|id| self.inert(id)) {
            return false;
        }
        match by {
            FocusBy::Pointer => self.pointer_focus = node.is_some(),
            FocusBy::Keyboard => self.pointer_focus = false,
            FocusBy::Script(_) => {}
        }
        let visible = match (node, by) {
            (None, _) => false,
            (_, FocusBy::Keyboard) => true,
            // Nothing changes for the one that has it.
            (Some(_), _) if self.focus == node => self.focus_visible,
            (_, FocusBy::Script(Some(visible))) => visible,
            (Some(n), _) => !self.pointer_focus || forms::takes_text(self, n),
        };
        self.set_focus(node, visible)
    }

    /// A key was pressed: the focused element shows its focus from now on. Returns as
    /// [`Document::set_focus`].
    pub fn focus_key(&mut self) -> bool {
        self.pointer_focus = false;
        self.focus.is_some() && self.set_focus(self.focus, true)
    }

    /// Sets the focused element and whether it shows focus (`:focus-visible`). Returns whether
    /// anything changed; the elements whose `:focus`, `:focus-visible` or `:focus-within` state
    /// changed are logged as [`Mutation::State`].
    pub fn set_focus(&mut self, node: Option<NodeId>, visible: bool) -> bool {
        if node.is_some_and(|id| self.inert(id)) {
            return false;
        }
        let visible = visible && node.is_some();
        let old = std::mem::replace(&mut self.focus, node);
        let old_visible = std::mem::replace(&mut self.focus_visible, visible);
        if self.log_state_change(old, node, States::FOCUS) {
            return true;
        }
        if old_visible != visible
            && let Some(n) = node
        {
            self.record(Mutation::State {
                node: n,
                what: States::FOCUS,
            });
            return true;
        }
        false
    }

    /// Whether `node` is `target` or one of its ancestors (the `:hover` / `:active` rule).
    pub fn in_chain_of(&self, node: NodeId, target: Option<NodeId>) -> bool {
        let mut cur = target;
        while let Some(c) = cur {
            if c == node {
                return true;
            }
            cur = self.get(c).and_then(|n| n.parent());
        }
        false
    }

    /// The `:hover`, `:active`, `:focus` and `:target` elements that `subtree` contains (itself
    /// or a descendant): moving such a subtree changes the targets' ancestor chains.
    fn targets_in(&self, subtree: NodeId) -> [Option<(NodeId, States)>; 4] {
        [
            (self.hover, States::HOVER),
            (self.active, States::ACTIVE),
            (self.focus, States::FOCUS),
            (self.target, States::TARGET),
        ]
        .map(|(t, what)| {
            let t = t?;
            self.is_inclusive_ancestor(subtree, t).then_some((t, what))
        })
    }

    /// Records a [`Mutation::State`] for `node` and each of its ancestors: a move of the
    /// hover, active or focus target can change which ancestors match `:hover`, `:active`
    /// and `:focus-within`, so the subtrees of the chains it leaves and enters are restyled.
    fn log_state_chain(&mut self, target: Option<(NodeId, States)>) {
        let Some((node, what)) = target else {
            return;
        };
        let mut cur = Some(node).filter(|&n| self.get(n).is_some());
        while let Some(c) = cur {
            self.record(Mutation::State { node: c, what });
            cur = self.get(c).and_then(|n| n.parent());
        }
    }

    fn log_state_change(&mut self, old: Option<NodeId>, new: Option<NodeId>, what: States) -> bool {
        if old == new {
            return false;
        }
        let chain = |doc: &Document, from: Option<NodeId>| {
            let mut v = Vec::new();
            let mut cur = from.filter(|&n| doc.get(n).is_some());
            while let Some(c) = cur {
                v.push(c);
                cur = doc.get(c).and_then(|n| n.parent());
            }
            v
        };
        let (a, b) = (chain(self, old), chain(self, new));
        // An element that is in both chains matches what looks below it all the same, but only
        // one of the two is the focused element or the target itself.
        let itself = what.intersects(States::FOCUS) || what.intersects(States::TARGET);
        let ends = |n: &NodeId| itself && (Some(*n) == old || Some(*n) == new);
        for n in a.iter().filter(|n| !b.contains(n) || ends(n)) {
            self.record(Mutation::State { node: *n, what });
        }
        for n in b.iter().filter(|n| !a.contains(n)) {
            self.record(Mutation::State { node: *n, what });
        }
        true
    }

    // ---- liveness: pins and collection ----

    /// Pins `id`: the component containing it is kept by [`Document::collect`] while the pin is
    /// held, attached or not (script wrappers and similar owners of a node). Counted: every
    /// `pin` needs an [`Document::unpin`]. False, pinning nothing, for a stale id.
    pub fn pin(&mut self, id: NodeId) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        let c = self.pins.entry(id).or_insert(0);
        *c = c.saturating_add(1);
        true
    }

    /// Releases one pin of `id`. False if it was not pinned.
    pub fn unpin(&mut self, id: NodeId) -> bool {
        match self.pins.get_mut(&id) {
            Some(c) if *c > 1 => {
                *c -= 1;
                true
            }
            Some(_) => {
                self.pins.remove(&id);
                if !self.script_images.is_empty() && self.is_element(id, "img") {
                    self.script_images.retain(|n| *n != id);
                }
                true
            }
            None => false,
        }
    }

    /// Opt an image created by script into detached source selection. No
    /// fetch is initiated here. A full list leaves normal connected loading
    /// available. A connected image can make room for a detached one.
    pub fn track_script_image(&mut self, id: NodeId) {
        const MAX_SCRIPT_IMAGES: usize = 128;
        if !self.is_html_element(id)
            || !self.is_element(id, "img")
            || self.script_images.contains(&id)
        {
            return;
        }
        if self.script_images.len() >= MAX_SCRIPT_IMAGES {
            let mut ids = std::mem::take(&mut self.script_images);
            ids.retain(|&n| self.is_pinned(n) && !self.is_inclusive_ancestor(self.root(), n));
            self.script_images = ids;
        }
        if self.script_images.len() < MAX_SCRIPT_IMAGES {
            self.script_images.push(id);
        }
    }

    /// Visible to the active document's image loader, even before insertion.
    /// Stale, unpinned and inert template content can never initiate requests.
    pub fn detached_image_candidates(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.script_images.iter().copied().filter(|&n| {
            self.is_pinned(n)
                && self.get(n).is_some()
                && !self.is_inclusive_ancestor(self.root(), n)
                && !self.in_template_contents(n)
        })
    }

    /// Whether `id` holds at least one pin.
    pub fn is_pinned(&self, id: NodeId) -> bool {
        self.pins.contains_key(&id)
    }

    /// Frees every detached component that nothing keeps alive; see [`Document::collect_keeping`].
    pub fn collect(&mut self) -> usize {
        self.collect_keeping(&[])
    }

    /// Frees the detached components that are not reachable from the document node and hold no
    /// pin; returns the number of nodes freed. A freed slot's generation is bumped (ids made
    /// before read as absent) and the slot goes on the free list for `create_*` to reuse; a slot
    /// whose generation would wrap is retired instead. Kept: the document tree, components with
    /// a [`Document::pin`]ned node, components holding a node of `keep` (the caller's roots for
    /// this call) and components holding the hover, active, focused or target element.
    ///
    /// Call it at a point where no pass is walking the tree, with no id of a freed node still
    /// needed: ids that the caller holds across the call and must keep go in `keep`. A call
    /// while mutation records are unread frees nothing (they may name detached nodes).
    /// Cost: the candidate list and, when a node on it is detached, the nodes of those components,
    /// or the kept nodes and their ancestors if they are fewer.
    pub fn collect_keeping(&mut self, keep: &[NodeId]) -> usize {
        if self.candidates.is_empty() || self.has_pending_mutations() || self.has_observations() {
            return 0;
        }
        // Most calls find nothing detached. Nodes on the free list are not live.
        let nodes = &self.nodes;
        self.candidates.retain(|c| {
            let n = &nodes[c.index()];
            c.index() != 0 && n.live && n.generation == c.generation && n.parent.is_none()
        });
        if self.candidates.is_empty() {
            return 0;
        }
        let mut candidates = std::mem::take(&mut self.candidates);
        candidates.sort_unstable();
        candidates.dedup();
        let others: NodeSet = (keep.iter().copied())
            .chain(self.positions.held())
            .chain(
                [self.hover, self.active, self.focus, self.target]
                    .into_iter()
                    .flatten(),
            )
            .collect();
        let kept_roots = self
            .held_among(&candidates, &others)
            .unwrap_or_else(|| self.held_roots(&others));
        let mut freed = Vec::new();
        for c in candidates {
            let Some(n) = self.get(c) else { continue };
            if n.parent.is_some() {
                continue;
            }
            if kept_roots.contains(&c) {
                self.candidates.push(c);
            } else {
                self.free_component(c, &mut freed);
            }
        }
        self.prune_at = MIN_CANDIDATE_PRUNE.max(self.candidates.len() * 2);
        self.live -= freed.len();
        self.form.forget(&freed);
        freed.len()
    }

    /// Those of the detached `roots` with a node that is pinned or in `others` below them. `None`
    /// when they have more nodes than there are such nodes: a page can hold on to a few detached
    /// elements and have a wrapper for each of a large document.
    fn held_among(&self, roots: &[NodeId], others: &NodeSet) -> Option<NodeSet> {
        let mut left = self.pins.len() + others.len();
        let mut kept = NodeSet::default();
        for &root in roots {
            for n in self.descendants(root) {
                left = left.checked_sub(1)?;
                if self.pins.contains_key(&n) || others.contains(&n) {
                    kept.insert(root);
                    break;
                }
            }
        }
        Some(kept)
    }

    /// The roots of the trees with a node that is pinned or in `others`.
    fn held_roots(&self, others: &NodeSet) -> NodeSet {
        let mut kept = NodeSet::default();
        // The nodes whose root is known.
        let mut seen = vec![false; self.nodes.len()];
        for &h in self.pins.keys().chain(others) {
            if self.get(h).is_none() {
                continue;
            }
            let mut top = h;
            while !std::mem::replace(&mut seen[top.index()], true) {
                match self.nodes[top.index()].parent {
                    Some(p) => top = p,
                    None => {
                        kept.insert(top);
                    }
                }
            }
        }
        kept
    }

    /// Frees `root` and its descendants, and adds them to `freed`.
    fn free_component(&mut self, root: NodeId, freed: &mut Vec<NodeId>) {
        let from = freed.len();
        freed.extend(self.descendants(root));
        for &id in &freed[from..] {
            self.motion.remove(&id);
            self.style_sheets.remove(&id);
            self.xml_namespaces.remove(&id);
            self.canvases.remove(&id);
            self.cdata_sections.remove(&id);
            self.character_data_utf16.remove(&id);
            self.validation.forget(id);
            self.canvas_epochs.remove(&id);
            self.forget_invoker(id);
            self.aria.forget(id);
            self.attribute_handles.forget(id);
            self.forget_upgrade(id);
            self.forget_shadow(id);
            if let Some(entries) = self.attribute_starts.remove(&id) {
                self.attribute_start_count -= entries.len();
            }
            let n = &mut self.nodes[id.index()];
            n.data = NodeData::Comment(String::new());
            n.names = NameFilter::default();
            n.parent = None;
            n.first_child = None;
            n.last_child = None;
            n.prev_sibling = None;
            n.next_sibling = None;
            n.live = false;
            // A slot whose generation would wrap is retired: it is never reused.
            if let Some(next) = n.generation.checked_add(1) {
                n.generation = next;
                self.free.push(id.index);
            }
        }
    }

    // ---- mutation log ----

    /// Starts recording mutations (they are not recorded before: the parser builds the tree
    /// without a log, and a document nobody observes pays nothing). `lodestone` turns it on once
    /// the initial parse is done. Idempotent.
    pub fn enable_mutation_log(&mut self) {
        self.log.enabled = true;
    }

    /// Whether mutations are being recorded.
    pub fn mutation_log_enabled(&self) -> bool {
        self.log.enabled
    }

    /// How many records the log takes for this document right now before it is compacted:
    /// `max(8192, nodes / 2)`. A script that changes the same nodes in a loop records little that
    /// is new, and what is left after [`Document::compact_mutations`] is kept. When that is more
    /// than four times this the log collapses (see [`MutationBatch::overflowed`]), so it cannot
    /// grow without bound.
    pub fn mutation_log_cap(&self) -> usize {
        MIN_MUTATION_LOG_CAP.max(self.nodes.len() / 2)
    }

    /// Whether there is anything for [`Document::take_mutations`] to return.
    pub fn has_pending_mutations(&self) -> bool {
        self.log.overflowed || !self.log.records.is_empty()
    }

    /// Takes the recorded mutations and starts a new log.
    pub fn take_mutations(&mut self) -> MutationBatch {
        let overflowed = std::mem::take(&mut self.log.overflowed);
        self.log.compacted = 0;
        MutationBatch {
            records: std::mem::take(&mut self.log.records),
            overflowed,
        }
    }

    /// Whether anything reads the records of changed children.
    fn changes_are_seen(&self) -> bool {
        self.log.enabled
            || self.log.observations.is_some()
            || self.custom.is_some()
            || self.has_shadow_roots()
            || !self.style_sheets.is_empty()
    }

    fn record(&mut self, m: Mutation) {
        self.record_detail(m, None, None, None);
    }

    fn record_detail(
        &mut self,
        m: Mutation,
        old: Option<&str>,
        previous: Option<NodeId>,
        next: Option<NodeId>,
    ) {
        self.record_change(m, old, None, previous, next, None);
    }

    /// Like [`Document::record_detail`], with exact UTF-16 old text for observers.
    fn record_text_detail(
        &mut self,
        m: Mutation,
        old: Option<&str>,
        old_utf16: Option<&[u16]>,
        previous: Option<NodeId>,
        next: Option<NodeId>,
    ) {
        self.record_change(m, old, old_utf16, previous, next, None);
    }

    fn record_change(
        &mut self,
        m: Mutation,
        old: Option<&str>,
        old_utf16: Option<&[u16]>,
        previous: Option<NodeId>,
        next: Option<NodeId>,
        attribute: Option<observations::AttributeName>,
    ) {
        if let Mutation::Attribute { node, name } = &m {
            // Another value of an attribute that stays names nothing new (and see
            // `remove_matching_attribute`).
            if old.is_none() || name.ends_with("class") {
                self.names_changed(*node);
            }
            if matches!(name.as_str(), "id" | "name") {
                self.enter_names(*node);
            }
        }
        if let Mutation::Attribute { node, name } = &m
            && name == "open"
            && self.is_details(*node)
            && self
                .element(*node)
                .is_some_and(|e| e.attr("open").is_some() != old.is_some())
            && self.details_toggles.len() < 1024
            && !self.details_toggles.iter().any(|(n, _)| n == node)
        {
            self.details_toggles.push((*node, old.is_some()));
        }
        if let Mutation::Attribute { node, name } = &m
            && let Some(kind) = self.layer(*node)
            && ((kind == Layer::Modal
                && name == "open"
                && self
                    .element(*node)
                    .is_some_and(|e| e.attr("open").is_none()))
                || (kind != Layer::Modal && name == "popover"))
        {
            self.set_layer(*node, None);
        }
        if let Mutation::Attribute { node, name } = &m {
            if name == "type" {
                self.file_type_changed(*node)
            }
            self.reset_canvas(*node, name);
            if name == "style" && !self.had_cq {
                self.had_cq = self.element(*node).is_some_and(style_has_cq);
            }
            self.note_handler(name);
        }
        if matches!(
            m,
            Mutation::Children { .. } | Mutation::Attribute { .. } | Mutation::Text { .. }
        ) {
            self.tree_revision = self.tree_revision.wrapping_add(1);
        }
        self.forget_style_sheets(&m);
        self.shadow_change(&m);
        self.note_change(&m);
        self.react(&m, old);
        self.observe_change(&m, old, old_utf16, previous, next, attribute);
        self.log_only(m);
    }

    /// Records `m` for style and layout only: no observer or custom element sees it.
    fn log_only(&mut self, m: Mutation) {
        if !self.log.enabled || self.log.overflowed {
            return;
        }
        if matches!(m, Mutation::Canvas { .. }) && self.log.records.last() == Some(&m) {
            // One for each drawing command.
            return;
        }
        let cap = self.mutation_log_cap();
        // Twice what the last time left: the work stays in proportion to the records.
        if self.log.records.len() >= cap.max(2 * self.log.compacted) {
            let mut batch = self.take_mutations();
            self.compact_mutations(&mut batch);
            self.log.compacted = log_size(&batch.records);
            self.log.records = batch.records;
            self.log.overflowed = batch.overflowed;
            if self.log.overflowed {
                return;
            }
        }
        self.log.records.push(m);
    }

    /// Makes the records of `batch` as few as say the same: one for each node and what changed
    /// at it. Records are read together, against the tree as it
    /// is then, so what is left does not have to keep their order. A batch that still holds more
    /// than four times [`Document::mutation_log_cap`] overflows.
    pub fn compact_mutations(&self, batch: &mut MutationBatch) {
        type Seen =
            std::collections::HashSet<(NodeId, std::mem::Discriminant<Mutation>), NodeHashing>;
        let mut seen = Seen::default();
        let mut attributes: NodeMap<Vec<String>> = Default::default();
        let mut states: NodeMap<States> = Default::default();
        // Where the children of a node are in `kept`, and how many records that was.
        let mut parents: NodeMap<(usize, usize)> = Default::default();
        let mut kept: Vec<Mutation> = Vec::new();
        for m in std::mem::take(&mut batch.records) {
            let new = match &m {
                Mutation::Attribute { node, name } => {
                    let names = attributes.entry(*node).or_default();
                    let new = !names.contains(name);
                    if new {
                        names.push(name.clone());
                    }
                    new
                }
                Mutation::Children {
                    parent,
                    added,
                    removed,
                    gaps,
                } if !(added.is_empty() && removed.is_empty()) => {
                    let (at, records) = parents.entry(*parent).or_insert((kept.len(), 0));
                    *records += 1;
                    if let Some(Mutation::Children {
                        added: all_added,
                        removed: all_removed,
                        gaps: all_gaps,
                        ..
                    }) = kept.get_mut(*at)
                    {
                        all_added.extend(added);
                        all_removed.extend(removed);
                        all_gaps.extend(gaps);
                        continue;
                    }
                    true
                }
                Mutation::State { node, what } => {
                    let known = states.entry(*node).or_default();
                    let new = !known.contains(*what);
                    *known |= *what;
                    new
                }
                // Without nodes: that the children are shown elsewhere.
                Mutation::Children { parent: node, .. }
                | Mutation::Text { node }
                | Mutation::Editing { node }
                | Mutation::DesignMode { node }
                | Mutation::Fonts { node }
                | Mutation::Sheets { node }
                | Mutation::Motion { node }
                | Mutation::Smil { node }
                | Mutation::Canvas { node }
                | Mutation::TopLayer { node } => seen.insert((*node, std::mem::discriminant(&m))),
            };
            if new {
                kept.push(m);
            }
        }
        let mut once = NodeSet::default();
        for (at, _) in parents.into_values().filter(|&(_, records)| records > 1) {
            if let Mutation::Children {
                added,
                removed,
                gaps,
                ..
            } = &mut kept[at]
            {
                for list in [added, removed] {
                    once.clear();
                    list.retain(|&n| once.insert(n));
                }
                once.clear();
                let mut at_end = false;
                gaps.retain(|gap| match gap {
                    Some(n) => once.insert(*n),
                    None => !std::mem::replace(&mut at_end, true),
                });
            }
        }
        batch.records = kept;
        if log_size(&batch.records) > MAX_LOG_CAPS * self.mutation_log_cap() {
            batch.records = Vec::new();
            batch.overflowed = true;
        }
    }

    /// Structural and character changes invalidate XPath iterators even
    /// after the observer queue or layout log has been drained.
    pub fn tree_revision(&self) -> u64 {
        self.tree_revision
    }

    pub fn fonts_changed(&mut self) {
        self.record(Mutation::Fonts { node: self.root() });
    }

    /// Constructed sheet sources. The rendering host must authorize these
    /// through its inline-style CSP gate before parsing them.
    pub fn adopted_styles(&self) -> &[String] {
        &self.adopted_styles
    }
    pub fn registered_properties(&self) -> &[(String, String)] {
        &self.registered_properties
    }
    pub fn register_property(&mut self, name: String, source: String) {
        self.registered_properties.push((name, source));
        self.record(Mutation::Sheets { node: self.root() });
    }
    pub fn set_adopted_styles(&mut self, styles: Vec<String>) {
        if styles != self.adopted_styles {
            self.adopted_styles = styles;
            self.record(Mutation::Sheets { node: self.root() });
        }
    }

    /// The element data of `id`; `None` for a node that is not an element and for a stale id.
    #[inline]
    pub fn element(&self, id: NodeId) -> Option<&ElementData> {
        match &self.get(id)?.data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    /// Sets or replaces the unqualified attribute `name` on the element `id`
    /// (ASCII lower-cased, like [`ElementData::set_attr`]). Returns false and
    /// changes nothing if `id` is not an element.
    pub fn set_attribute(&mut self, id: NodeId, name: &str, value: impl Into<String>) -> bool {
        self.write_attribute(id, name, value.into(), Lookup::Folded, false)
    }

    /// Element.setAttribute matches an existing qualified name, preserving
    /// its prefix. A new attribute with a literal colon has no namespace.
    pub fn set_qualified_attribute(
        &mut self,
        id: NodeId,
        name: &str,
        value: impl Into<String>,
    ) -> bool {
        self.write_attribute(id, name, value.into(), Lookup::Qualified, false)
    }

    /// `setAttributeNS` without a namespace: like [`Document::set_qualified_attribute`], but
    /// an attribute in a namespace never matches.
    pub fn set_plain_attribute(
        &mut self,
        id: NodeId,
        name: &str,
        value: impl Into<String>,
    ) -> bool {
        self.write_attribute(id, name, value.into(), Lookup::Plain, false)
    }

    fn write_attribute(
        &mut self,
        id: NodeId,
        name: &str,
        value: String,
        by: Lookup,
        from_cssom: bool,
    ) -> bool {
        let blocked = self.inline_styles_blocked;
        let observing = self.log.observations.is_some();
        let mut observed = None;
        let lowered = name.to_ascii_lowercase();
        // Attribute writes clear an explicit reference, including same-value writes.
        self.clear_invoker_attribute(id, &lowered);
        self.forget_attribute_start(id, &lowered);
        self.aria.clear(id, &lowered, false);
        let Some(NodeData::Element(e)) = self.get_mut(id).map(|n| &mut n.data) else {
            return false;
        };
        let change = Mutation::Attribute {
            node: id,
            name: lowered,
        };
        let ns = e.namespace;
        let mut local = None;
        let old = if let Some(a) = e.attrs.iter_mut().find(|a| match by {
            Lookup::Qualified => a.matches_dom(ns, name),
            Lookup::Plain => a.is_plain() && a.matches_dom(ns, name),
            Lookup::Folded => a.is_plain() && a.name.eq_ignore_ascii_case(name),
        }) {
            observed = observing.then(|| observations::AttributeName::capture(a, ns));
            let counts = std::mem::replace(&mut a.from_cssom, from_cssom);
            if a.value == value && (counts == from_cssom || !blocked) {
                // A same-value write is observable but needs no restyle.
                if let Mutation::Attribute { name, .. } = &change {
                    self.reset_canvas(id, name)
                }
                self.react(&change, Some(&value));
                self.observe_change(&change, Some(&value), None, None, None, observed);
                return true;
            }
            local = a.prefix.is_some().then(|| a.name.to_ascii_lowercase());
            Some(std::mem::replace(&mut a.value, value))
        } else {
            if by != Lookup::Folded && ns != Namespace::Html {
                let a = Attribute::adjusted(None, name, value);
                observed = observing.then(|| observations::AttributeName::capture(&a, ns));
                e.attrs.push(a);
            } else {
                e.set_attr(name, value);
            }
            if from_cssom && let Some(a) = e.attrs.iter_mut().find(|a| a.matches("style")) {
                a.from_cssom = true;
            }
            None
        };
        let opened = name.eq_ignore_ascii_case("open") && old.is_none();
        let regroup = name.eq_ignore_ascii_case("name");
        self.record_change(change, old.as_deref(), None, None, None, observed);
        self.log_local_name(id, local);
        if (opened || regroup)
            && self.is_details(id)
            && let Some(group) = self
                .element(id)
                .filter(|e| e.attr("open").is_some())
                .and_then(|e| e.attr("name"))
                .filter(|s| !s.is_empty())
        {
            let root = self.ancestors(id).last().unwrap_or(id);
            let others: Vec<_> = self
                .descendants(root)
                .filter(|&n| {
                    n != id
                        && self.is_details(n)
                        && self.element(n).is_some_and(|e| {
                            e.attr("open").is_some() && e.attr("name") == Some(group)
                        })
                })
                .collect();
            if regroup && !others.is_empty() {
                self.remove_attribute(id, "open");
            } else {
                for n in others {
                    self.remove_attribute(n, "open");
                }
            }
        }
        true
    }

    /// Sets or replaces the attribute `new` stands for: the one with the same prefix, local
    /// name and namespace (all compared exactly). For an attribute in a namespace; one in none
    /// is written with [`Document::set_qualified_attribute`]. Returns false if `id` is not an
    /// element.
    pub fn set_namespaced_attribute(&mut self, id: NodeId, new: Attribute) -> bool {
        let observing = self.log.observations.is_some();
        let Some(NodeData::Element(e)) = self.get_mut(id).map(|n| &mut n.data) else {
            return false;
        };
        let observed = observing.then(|| observations::AttributeName::capture(&new, e.namespace));
        let change = Mutation::Attribute {
            node: id,
            name: new.qualified_name().to_ascii_lowercase(),
        };
        let local = new.prefix.is_some().then(|| new.name.to_ascii_lowercase());
        let same = |a: &&mut Attribute| {
            a.prefix == new.prefix && a.name == new.name && a.namespace == new.namespace
        };
        let old = match e.attrs.iter_mut().find(same) {
            Some(a) => {
                a.from_cssom = false;
                Some(std::mem::replace(&mut a.value, new.value))
            }
            None => {
                e.attrs.push(new);
                None
            }
        };
        self.record_change(change, old.as_deref(), None, None, None, observed);
        self.log_local_name(id, local);
        true
    }

    /// Selectors ask for a prefixed attribute by its local name too (`[svg|href]`), and a
    /// change is recorded by the whole name.
    fn log_local_name(&mut self, id: NodeId, local: Option<String>) {
        if let Some(name) = local {
            self.log_only(Mutation::Attribute { node: id, name });
        }
    }

    /// Removes the attribute `name` (ASCII case-insensitive; may be a qualified
    /// name such as `xlink:href`) from the element `id`. Returns true if an
    /// attribute was removed; false if there was none or `id` is not an element.
    pub fn remove_attribute(&mut self, id: NodeId, name: &str) -> bool {
        self.remove_matching_attribute(id, |a, _| a.matches(name))
    }

    /// DOM removal uses the same matching as Element.getAttribute.
    pub fn remove_qualified_attribute(&mut self, id: NodeId, name: &str) -> bool {
        self.remove_matching_attribute(id, |a, ns| a.matches_dom(ns, name))
    }

    fn remove_matching_attribute(
        &mut self,
        id: NodeId,
        matches: impl Fn(&Attribute, Namespace) -> bool,
    ) -> bool {
        let observing = self.log.observations.is_some();
        let Some(NodeData::Element(e)) = self.get_mut(id).map(|n| &mut n.data) else {
            return false;
        };
        match e.attrs.iter().position(|a| matches(a, e.namespace)) {
            Some(i) => {
                let removed = e.attrs.remove(i);
                let observed =
                    observing.then(|| observations::AttributeName::capture(&removed, e.namespace));
                self.names_changed(id);
                self.clear_invoker_attribute(id, &removed.name);
                self.forget_attribute_start(id, &removed.name);
                self.aria.clear(id, &removed.name, false);
                self.record_change(
                    Mutation::Attribute {
                        node: id,
                        name: removed.name.to_ascii_lowercase(),
                    },
                    Some(&removed.value),
                    None,
                    None,
                    None,
                    observed,
                );
                if removed.prefix.is_some() {
                    // Observers have the local name. Selectors ask for the whole name, by which
                    // setting it is recorded too (`xml:lang`, `xmlns:svg`).
                    let name = removed.qualified_name().to_ascii_lowercase();
                    self.log_only(Mutation::Attribute { node: id, name });
                }
                self.attribute_handles.remove(id, i, removed.value);
                true
            }
            None => false,
        }
    }

    /// Adds each `(name, value)` pair that the element `id` does not have yet
    /// (the HTML parser's "add attributes to an existing element" step), while
    /// the element holds fewer than `max_attrs` attributes. Returns false if
    /// `id` is not an element.
    pub fn merge_attrs_if_absent(
        &mut self,
        id: NodeId,
        attrs: impl IntoIterator<Item = (String, String)>,
        max_attrs: usize,
    ) -> bool {
        let Some(NodeData::Element(e)) = self.get_mut(id).map(|n| &mut n.data) else {
            return false;
        };
        let mut added = Vec::new();
        for (n, v) in attrs {
            if e.attr(&n).is_none() && e.attrs.len() < max_attrs {
                let a = Attribute::new(n, v);
                added.push(a.name.clone());
                e.attrs.push(a);
            }
        }
        for name in added {
            self.record(Mutation::Attribute { node: id, name });
        }
        true
    }

    /// Replaces the character data of a text, comment or processing instruction node. Returns false
    /// and changes nothing for any other node kind.
    ///
    /// Setting identical text is observable but needs no restyle.
    pub fn set_text(&mut self, id: NodeId, text: impl Into<String>) -> bool {
        self.set_edited_text(id, text, 0, usize::MAX, 0)
    }

    /// Like set_text, with the edited span and replacement length in UTF-16 units.
    pub fn set_edited_text(
        &mut self,
        id: NodeId,
        text: impl Into<String>,
        offset: usize,
        count: usize,
        added: usize,
    ) -> bool {
        self.text_changed(id, offset, count, added);
        let text = text.into();
        let is_char = matches!(
            self.get(id).map(|n| &n.data),
            Some(NodeData::Text(_) | NodeData::Comment(_) | NodeData::ProcessingInstruction { .. })
        );
        if !is_char {
            return false;
        }
        // A string set from Rust is well formed: any old exact UTF-16 side entry is gone.
        let old_units = self.character_data_utf16.remove(&id);
        let same = match &old_units {
            Some(units) => units.iter().copied().eq(text.encode_utf16()),
            None => matches!(
                self.data(id),
                NodeData::Text(t)
                    | NodeData::Comment(t)
                    | NodeData::ProcessingInstruction { data: t, .. }
                    if *t == text
            ),
        };
        let Some(
            NodeData::Text(t)
            | NodeData::Comment(t)
            | NodeData::ProcessingInstruction { data: t, .. },
        ) = self.get_mut(id).map(|n| &mut n.data)
        else {
            return false;
        };
        let change = Mutation::Text { node: id };
        if !same {
            let old = std::mem::replace(t, text);
            self.record_text_detail(change, Some(&old), old_units.as_deref(), None, None);
        } else {
            self.observe_change(&change, Some(&text), old_units.as_deref(), None, None, None);
            if let Some(units) = old_units {
                self.character_data_utf16.insert(id, units);
            }
        }
        true
    }

    /// The exact UTF-16 data of character-data node `id`, when it has unpaired surrogates.
    /// `None` when [`NodeData`] already holds the exact text: the common case.
    pub fn data_utf16(&self, id: NodeId) -> Option<&[u16]> {
        self.character_data_utf16.get(&id).map(|units| &**units)
    }

    /// Sets the character data of a text, comment or processing-instruction node from UTF-16
    /// code units, keeping unpaired surrogates for script in a side table while the layout's
    /// [`NodeData`] string holds U+FFFD for each one.
    pub fn set_text_utf16(
        &mut self,
        id: NodeId,
        units: &[u16],
        offset: usize,
        count: usize,
        added: usize,
    ) -> bool {
        let (old_view, old_units) = {
            let Some(node) = self.get(id) else {
                return false;
            };
            let view = match &node.data {
                NodeData::Text(t) | NodeData::Comment(t) => t.clone(),
                NodeData::ProcessingInstruction { data: t, .. } => t.clone(),
                _ => return false,
            };
            let old_units = self
                .character_data_utf16
                .get(&id)
                .map(|units| units.to_vec());
            (view, old_units)
        };
        let same = match &old_units {
            Some(old) => old.as_slice() == units,
            None => old_view.encode_utf16().eq(units.iter().copied()),
        };
        let (new_view, lone) = decode_utf16_view(units);
        self.text_changed(id, offset, count, added);
        let Some(
            NodeData::Text(t)
            | NodeData::Comment(t)
            | NodeData::ProcessingInstruction { data: t, .. },
        ) = self.get_mut(id).map(|n| &mut n.data)
        else {
            return false;
        };
        *t = new_view.clone();
        if lone {
            self.character_data_utf16
                .insert(id, units.to_vec().into_boxed_slice());
        } else {
            self.character_data_utf16.remove(&id);
        }
        let change = Mutation::Text { node: id };
        if same {
            self.observe_change(
                &change,
                Some(&new_view),
                old_units.as_deref(),
                None,
                None,
                None,
            );
        } else {
            self.record_text_detail(change, Some(&old_view), old_units.as_deref(), None, None);
        }
        true
    }

    /// Appends to the character data of a text node. Returns false and changes
    /// nothing if `id` is not a text node, or is a CDATA section (which stays as it was written).
    pub fn append_text_data(&mut self, id: NodeId, text: &str) -> bool {
        if self.is_cdata_section(id) {
            return false;
        }
        if !matches!(self.get(id).map(|n| &n.data), Some(NodeData::Text(_))) {
            return false;
        }
        if text.is_empty() {
            return true;
        }
        if let Some(units) = self.character_data_utf16.remove(&id) {
            let old_view = match self.data(id) {
                NodeData::Text(t) => t.clone(),
                _ => return false,
            };
            let mut next = units.to_vec();
            next.extend(text.encode_utf16());
            let (view, lone) = decode_utf16_view(&next);
            self.record_text_detail(
                Mutation::Text { node: id },
                Some(&old_view),
                Some(&units),
                None,
                None,
            );
            self.nodes[id.index()].data = NodeData::Text(view);
            if lone {
                self.character_data_utf16
                    .insert(id, next.into_boxed_slice());
            }
            return true;
        }
        match self.get_mut(id).map(|n| &mut n.data) {
            Some(NodeData::Text(t)) => {
                let mut value = std::mem::take(t);
                self.record_detail(Mutation::Text { node: id }, Some(&value), None, None);
                value.push_str(text);
                self.nodes[id.index()].data = NodeData::Text(value);
                true
            }
            _ => false,
        }
    }

    /// True if `id` is an element with local name `name` (case-insensitive).
    pub fn is_element(&self, id: NodeId, name: &str) -> bool {
        self.element(id)
            .is_some_and(|e| e.name.eq_ignore_ascii_case(name))
    }

    /// Whether `id` is an HTML `details` element.
    pub fn is_details(&self, id: NodeId) -> bool {
        self.element(id)
            .is_some_and(|e| e.namespace == Namespace::Html && e.name == "details")
    }

    /// The first HTML `summary` child of `details` (HTML §4.11.1: the "summary element" of a
    /// details element); `None` if there is none.
    pub fn first_summary(&self, details: NodeId) -> Option<NodeId> {
        self.children(details).find(|&c| {
            self.element(c)
                .is_some_and(|e| e.namespace == Namespace::Html && e.name == "summary")
        })
    }

    fn push(&mut self, data: NodeData) -> NodeId {
        let id = if let Some(index) = self.free.pop() {
            let n = &mut self.nodes[index as usize];
            n.names = NameFilter::of(&data);
            n.data = data;
            n.live = true;
            NodeId {
                index,
                generation: n.generation,
            }
        } else {
            let index = u32::try_from(self.nodes.len()).expect("too many DOM nodes");
            self.nodes.push(Self::raw(data, 0));
            self.stamps.grow();
            NodeId {
                index,
                generation: 0,
            }
        };
        self.live += 1;
        self.add_candidate(id);
        self.enter_names(id);
        id
    }

    fn add_candidate(&mut self, id: NodeId) {
        if self.candidates.len() >= self.prune_at {
            // Attached nodes and duplicates are not garbage candidates.
            let nodes = &self.nodes;
            self.candidates
                .retain(|c| nodes[c.index()].live && nodes[c.index()].parent.is_none());
            self.candidates.sort_unstable();
            self.candidates.dedup();
            self.prune_at = MIN_CANDIDATE_PRUNE.max(self.candidates.len() * 2);
        }
        self.candidates.push(id);
    }

    /// Creates a detached HTML element.
    pub fn create_element(&mut self, name: &str, attrs: Vec<Attribute>) -> NodeId {
        self.create_element_in(name, Namespace::Html, attrs)
    }

    /// Creates a detached element in `namespace`.
    pub fn create_element_in(
        &mut self,
        name: impl Into<String>,
        namespace: Namespace,
        attrs: Vec<Attribute>,
    ) -> NodeId {
        self.create_element_in_with_is(name, namespace, attrs, None)
    }

    /// Creates a detached element in `namespace` with an is value.
    pub fn create_element_in_with_is(
        &mut self,
        name: impl Into<String>,
        namespace: Namespace,
        attrs: Vec<Attribute>,
        is: Option<String>,
    ) -> NodeId {
        let element = ElementData::new_in_with_is(namespace, name, attrs, is);
        self.enter_element(&element);
        self.push(NodeData::Element(element))
    }

    /// The is value of an element.
    pub fn element_is(&self, id: NodeId) -> Option<&str> {
        self.element(id).and_then(|e| e.is.as_deref())
    }

    /// Create an inert XML element with a namespace fixed at creation time.
    /// The empty URI represents an explicit null namespace.
    pub fn create_xml_element(
        &mut self,
        name: impl Into<String>,
        uri: &str,
        attrs: Vec<Attribute>,
    ) -> NodeId {
        self.create_xml_element_with_is(name, uri, attrs, None)
    }

    /// Create an inert XML element with a namespace and an is value.
    pub fn create_xml_element_with_is(
        &mut self,
        name: impl Into<String>,
        uri: &str,
        attrs: Vec<Attribute>,
        is: Option<String>,
    ) -> NodeId {
        let id = self.create_element_in_with_is(name, Namespace::Xml, attrs, is);
        self.xml_namespaces.insert(id, uri.into());
        id
    }

    /// The namespace passed to [`Self::create_xml_element`], including an
    /// empty URI. Low-level trees built from lexical names and declarations
    /// alone have no entry and can still use in-scope bindings.
    pub fn xml_namespace(&self, id: NodeId) -> Option<&str> {
        self.xml_namespaces.get(&id).map(AsRef::as_ref)
    }

    fn enter_element(&mut self, element: &ElementData) {
        self.had_base |= element.name == "base";
        self.had_images |= shows_images(element);
        self.had_cq |= style_has_cq(element);
        self.had_smil |= element.namespace == Namespace::Svg
            && matches!(element.name.as_str(), "animate" | "set");
        element
            .attrs
            .iter()
            .for_each(|a| self.note_handler(&a.name));
    }

    fn note_handler(&mut self, name: &str) {
        let on = |n: &str| {
            n.as_bytes()
                .get(..2)
                .is_some_and(|b| b.eq_ignore_ascii_case(b"on"))
        };
        if on(name)
            && self.had_handlers.len() <= MAX_HANDLER_NAMES
            && !self
                .had_handlers
                .iter()
                .any(|h| h.eq_ignore_ascii_case(name))
        {
            self.had_handlers.push(name.to_ascii_lowercase());
        }
    }

    /// Whether an element can have one of the event handler content attributes `names` (in lower
    /// case): when none can, nobody has to look for one.
    pub fn may_have_handlers(&self, names: &[&str]) -> bool {
        self.had_handlers.len() > MAX_HANDLER_NAMES
            || self.had_handlers.iter().any(|h| names.contains(&&**h))
    }

    /// Whether the document can have an element that [`shows_images`] holds for: when it cannot,
    /// nobody has to look for one.
    pub fn may_have_images(&self) -> bool {
        self.had_images
    }

    /// Whether the document can have a `<base>`: when it cannot, nobody has to look for one.
    pub fn may_have_base(&self) -> bool {
        self.had_base
    }

    /// Whether a `style` attribute can have a container query length unit (`cqw` and so on).
    pub fn styles_may_use_cq_units(&self) -> bool {
        self.had_cq
    }

    /// Whether the document can have SMIL animation elements (`<animate>` or `<set>` in SVG):
    /// when it cannot, nobody has to look for animations.
    pub fn may_have_smil_animations(&self) -> bool {
        self.had_smil
    }

    /// Moves what the node `from` of `source` holds into a new detached node of this document:
    /// `None` for a document or a doctype. The children stay behind, and `from` holds nothing
    /// after it.
    pub fn take_node(&mut self, source: &mut Document, from: NodeId) -> Option<NodeId> {
        if matches!(
            source.data(from),
            NodeData::Document | NodeData::Doctype { .. }
        ) {
            return None;
        }
        let utf16 = source.character_data_utf16.remove(&from);
        let data = match &mut source.nodes[from.index()].data {
            NodeData::Document | NodeData::Doctype { .. } => return None,
            NodeData::ShadowRoot(init) => {
                let init = *init;
                return Some(self.create_shadow_root(init));
            }
            data => std::mem::replace(data, NodeData::TemplateContents),
        };
        if let NodeData::Element(element) = &data {
            self.enter_element(element);
        }
        let cdata = source.cdata_sections.remove(&from).is_some();
        let id = self.push(data);
        if cdata {
            self.cdata_sections.insert(id, ());
        }
        if let Some(units) = utf16 {
            self.character_data_utf16.insert(id, units);
        }
        Some(id)
    }

    /// The namespace of the element `id` (HTML for non-elements).
    pub fn namespace(&self, id: NodeId) -> Namespace {
        self.element(id).map_or(Namespace::Html, |e| e.namespace)
    }

    /// Whether `id` is an element in the HTML namespace.
    pub fn is_html_element(&self, id: NodeId) -> bool {
        self.element(id)
            .is_some_and(|e| e.namespace == Namespace::Html)
    }

    /// Creates a detached text node.
    pub fn create_text(&mut self, text: impl Into<String>) -> NodeId {
        self.push(NodeData::Text(text.into()))
    }

    /// Creates a detached text node from UTF-16 code units; see [`Document::set_text_utf16`].
    pub fn create_text_utf16(&mut self, units: &[u16]) -> NodeId {
        self.push_units(units, NodeData::Text)
    }

    /// Creates a detached CDATA section: a text node that is marked as one, so everything that
    /// reads text reads it.
    pub fn create_cdata_section(&mut self, text: impl Into<String>) -> NodeId {
        let id = self.create_text(text);
        self.cdata_sections.insert(id, ());
        id
    }

    /// Creates a detached CDATA section from UTF-16 code units.
    pub fn create_cdata_section_utf16(&mut self, units: &[u16]) -> NodeId {
        let id = self.create_text_utf16(units);
        self.cdata_sections.insert(id, ());
        id
    }

    fn push_units(&mut self, units: &[u16], make: impl FnOnce(String) -> NodeData) -> NodeId {
        let (view, lone) = decode_utf16_view(units);
        let id = self.push(make(view));
        if lone {
            self.character_data_utf16
                .insert(id, units.to_vec().into_boxed_slice());
        }
        id
    }

    /// Whether the text node `id` is a CDATA section.
    #[inline]
    pub fn is_cdata_section(&self, id: NodeId) -> bool {
        !self.cdata_sections.is_empty() && self.cdata_sections.contains_key(&id)
    }

    /// Creates a detached comment node.
    pub fn create_comment(&mut self, text: impl Into<String>) -> NodeId {
        self.push(NodeData::Comment(text.into()))
    }

    /// Creates a detached comment node from UTF-16 code units.
    pub fn create_comment_utf16(&mut self, units: &[u16]) -> NodeId {
        self.push_units(units, NodeData::Comment)
    }

    /// Creates a detached processing instruction node.
    pub fn create_processing_instruction(
        &mut self,
        target: impl Into<String>,
        data: impl Into<String>,
    ) -> NodeId {
        self.push(NodeData::ProcessingInstruction {
            target: target.into(),
            data: data.into(),
        })
    }

    /// Creates a detached processing instruction node from UTF-16 data units.
    pub fn create_processing_instruction_utf16(
        &mut self,
        target: impl Into<String>,
        units: &[u16],
    ) -> NodeId {
        let target = target.into();
        self.push_units(units, |data| NodeData::ProcessingInstruction {
            target,
            data,
        })
    }

    /// Creates a detached template contents node.
    pub fn create_template_contents(&mut self) -> NodeId {
        self.push(NodeData::TemplateContents)
    }

    /// The template contents node of the `template` element `template`, if any.
    /// It is the element's first child; it is created with the element itself.
    pub fn template_contents(&self, template: NodeId) -> Option<NodeId> {
        let first = self.node(template).first_child?;
        match self.data(first) {
            NodeData::TemplateContents => Some(first),
            _ => None,
        }
    }

    /// Whether `id` is a template contents node or is inside one. Those nodes
    /// are not part of the document in the HTML sense: they are never
    /// rendered, and their `title` and `style` elements do not affect it.
    pub fn in_template_contents(&self, id: NodeId) -> bool {
        std::iter::once(id)
            .chain(self.ancestors(id))
            .any(|n| matches!(self.data(n), NodeData::TemplateContents))
    }

    /// Creates a detached doctype node.
    pub fn create_doctype(&mut self, name: &str, public_id: &str, system_id: &str) -> NodeId {
        self.push(NodeData::Doctype {
            name: name.to_string(),
            public_id: public_id.to_string(),
            system_id: system_id.to_string(),
        })
    }

    /// True if `ancestor` is `node` or one of its ancestors.
    pub fn is_inclusive_ancestor(&self, ancestor: NodeId, node: NodeId) -> bool {
        let mut cur = Some(node);
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = self.node(c).parent;
        }
        false
    }

    /// Removes `id` from its parent. The node (and its subtree) stays in the arena until
    /// [`Document::collect`] frees it (it can be inserted again before that).
    /// Detaching a node without a parent (or a stale id) does nothing.
    pub fn detach(&mut self, id: NodeId) {
        // Moving the hover, active or focus target changes which ancestors of it match
        // `:hover`, `:active` and `:focus-within`: log the chain it leaves.
        let targets = self.targets_in(id);
        for t in targets {
            self.log_state_chain(t);
        }
        if self.unlink(id, false) {
            self.add_candidate(id);
        }
    }

    /// Unlink and log the child's former neighbours before they can change.
    fn unlink(&mut self, id: NodeId, preserve: bool) -> bool {
        let Some(n) = self.get(id) else { return false };
        let Some(parent) = n.parent else { return false };
        let (prev, next) = (n.prev_sibling, n.next_sibling);
        if !preserve {
            self.drop_layers_under(id);
        }
        self.before_remove(id, parent, preserve);
        match prev {
            Some(p) => self.nodes[p.index()].next_sibling = next,
            None => self.nodes[parent.index()].first_child = next,
        }
        match next {
            Some(n) => self.nodes[n.index()].prev_sibling = prev,
            None => self.nodes[parent.index()].last_child = prev,
        }
        let n = &mut self.nodes[id.index()];
        n.parent = None;
        n.prev_sibling = None;
        n.next_sibling = None;
        let mut gaps = Vec::new();
        if self.element(id).is_some() {
            let mut after = next;
            while let Some(n) = after.filter(|&n| self.element(n).is_none()) {
                after = self.nodes[n.index()].next_sibling;
            }
            gaps.push(after);
        }
        self.record_detail(
            Mutation::Children {
                parent,
                added: Vec::new(),
                removed: vec![id],
                gaps,
            },
            None,
            prev,
            next,
        );
        true
    }

    /// Appends `child` as the last child of `parent`, detaching it first.
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), DomError> {
        self.insert_before(parent, child, None)
    }

    /// Inserts `child` before `reference` (or at the end when `None`), detaching it first.
    pub fn insert_before(
        &mut self,
        parent: NodeId,
        child: NodeId,
        reference: Option<NodeId>,
    ) -> Result<(), DomError> {
        self.insert_impl(parent, child, reference, false)
    }

    /// Reorder a node in one tree without discarding layers or selection.
    /// Both child-list mutations still reach the layout log and observers.
    pub fn move_before(
        &mut self,
        parent: NodeId,
        child: NodeId,
        reference: Option<NodeId>,
    ) -> Result<(), DomError> {
        if self.get(child).and_then(|n| n.parent()).is_none()
            || self.get(parent).is_none()
            || self.ancestors(child).last().unwrap_or(child)
                != self.ancestors(parent).last().unwrap_or(parent)
        {
            return Err(DomError::HierarchyRequest);
        }
        let registry = self.custom.take();
        let result = self.insert_impl(parent, child, reference, true);
        self.custom = registry;
        result
    }
    fn insert_impl(
        &mut self,
        parent: NodeId,
        child: NodeId,
        reference: Option<NodeId>,
        preserve: bool,
    ) -> Result<(), DomError> {
        if child == self.root() {
            return Err(DomError::InvalidNode);
        }
        if self.get(child).is_none() || self.get(parent).is_none() {
            return Err(DomError::NotFound);
        }
        // A shadow root stays the first child of its host.
        let reference = match reference {
            Some(r) if self.shadow_init(r).is_some() && self.shadow_init(child).is_none() => {
                if self.node(r).parent != Some(parent) {
                    return Err(DomError::NotFound);
                }
                self.node(r).next_sibling
            }
            other => other,
        };
        // A node without children can only be an ancestor of `parent` by being it;
        // this keeps parser-style appends of fresh nodes O(1) in deep trees.
        let cycle = if self.node(child).first_child.is_none() {
            child == parent
        } else {
            self.is_inclusive_ancestor(child, parent)
        };
        if cycle {
            return Err(DomError::HierarchyRequest);
        }
        if let Some(r) = reference {
            if self.get(r).is_none_or(|n| n.parent != Some(parent)) {
                return Err(DomError::NotFound);
            }
            if r == child {
                return Ok(());
            }
        }
        // The hover, active and focus targets keep their identity when their subtree moves,
        // but the chain of ancestors that match `:hover`, `:active` and `:focus-within`
        // changes: log the chain they leave and the one they enter.
        let targets = self.targets_in(child);
        for t in targets {
            self.log_state_chain(t);
        }
        self.unlink(child, preserve);
        self.before_insert(parent, reference);
        let prev = match reference {
            Some(r) => self.node(r).prev_sibling,
            None => self.node(parent).last_child,
        };
        {
            let c = &mut self.nodes[child.index()];
            c.parent = Some(parent);
            c.prev_sibling = prev;
            c.next_sibling = reference;
        }
        match prev {
            Some(p) => self.nodes[p.index()].next_sibling = Some(child),
            None => self.nodes[parent.index()].first_child = Some(child),
        }
        match reference {
            Some(r) => self.nodes[r.index()].prev_sibling = Some(child),
            None => self.nodes[parent.index()].last_child = Some(child),
        }
        if self.changes_are_seen() {
            self.record_detail(
                Mutation::Children {
                    parent,
                    added: vec![child],
                    removed: Vec::new(),
                    gaps: Vec::new(),
                },
                None,
                prev,
                reference,
            );
        } else {
            // While a parser builds the tree.
            self.tree_revision = self.tree_revision.wrapping_add(1);
            self.note_children(parent, &[child]);
        }
        for t in targets {
            self.log_state_chain(t);
        }
        Ok(())
    }

    /// Appends the node `child` to `parent` where both were made just now and nothing has seen
    /// them: a subtree under construction. Only its insertion into a tree that a page can see is a
    /// change, so this records none.
    pub fn graft(&mut self, parent: NodeId, child: NodeId) {
        debug_assert!(self.node(child).parent.is_none() && child != parent);
        let prev = self.node(parent).last_child;
        let c = &mut self.nodes[child.index()];
        c.parent = Some(parent);
        c.prev_sibling = prev;
        match prev {
            Some(p) => self.nodes[p.index()].next_sibling = Some(child),
            None => self.nodes[parent.index()].first_child = Some(child),
        }
        self.nodes[parent.index()].last_child = Some(child);
        // It is no garbage of its own.
        if self.candidates.last() == Some(&child) {
            self.candidates.pop();
        }
        // The slots of a new shadow tree have the nodes assigned that come with it.
        if self.has_shadow_roots() {
            self.shadow_change(&Mutation::Children {
                parent,
                added: vec![child],
                removed: Vec::new(),
                gaps: Vec::new(),
            });
        }
    }

    /// Appends text to `parent`: merged into the last child if that is a text node,
    /// otherwise a new text node is created. This is what an HTML parser needs.
    pub fn append_text(&mut self, parent: NodeId, text: &str) {
        if let Some(last) = self.node(parent).last_child
            && self.append_text_data(last, text)
        {
            return;
        }
        let t = self.create_text(text);
        self.append_child(parent, t)
            .expect("a fresh text node can always be appended");
    }

    /// The children of `id`, in order.
    #[inline]
    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children {
            doc: self,
            next: self.node(id).first_child,
        }
    }

    /// `id` and all its descendants in tree (pre-)order.
    pub fn descendants(&self, id: NodeId) -> Descendants<'_> {
        Descendants {
            doc: self,
            root: id,
            next: Some(id),
        }
    }

    /// The ancestors of `id`, nearest first (excluding `id`).
    pub fn ancestors(&self, id: NodeId) -> Ancestors<'_> {
        Ancestors {
            doc: self,
            next: self.node(id).parent,
        }
    }

    /// The previous sibling that is an element.
    pub fn prev_element_sibling(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.node(id).prev_sibling;
        while let Some(c) = cur {
            if self.element(c).is_some() {
                return Some(c);
            }
            cur = self.node(c).prev_sibling;
        }
        None
    }

    /// The concatenated text of all text-node descendants; shadow trees below `id` are left out.
    pub fn text_content(&self, id: NodeId) -> String {
        let mut s = String::new();
        let mut push = |d| {
            if let NodeData::Text(t) = self.data(d) {
                s.push_str(t);
            }
        };
        if self.has_shadow_roots() {
            self.tree_descendants(id).for_each(&mut push);
        } else {
            self.descendants(id).for_each(&mut push);
        }
        s
    }

    /// The first HTML child element of `parent` named `name`.
    pub fn child_element(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.children(parent)
            .find(|&c| self.is_html_element(c) && self.is_element(c, name))
    }

    /// The root element (`<html>`), if any.
    pub fn document_element(&self) -> Option<NodeId> {
        self.children(self.root())
            .find(|&c| self.is_html_element(c))
    }

    pub fn head(&self) -> Option<NodeId> {
        self.child_element(self.document_element()?, "head")
    }

    pub fn body(&self) -> Option<NodeId> {
        self.child_element(self.document_element()?, "body")
    }

    /// The document title: text of the first HTML `<title>` element that is not
    /// inside template contents or a shadow tree, with whitespace collapsed and trimmed, as the
    /// HTML standard specifies.
    pub fn title(&self) -> Option<String> {
        let t = self
            .tree_descendants(self.root())
            .find(|&n| self.is_html_element(n) && self.is_element(n, "title"))?;
        Some(
            self.text_content(t)
                .split_ascii_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        )
    }

    /// All elements named `name` under `id` (inclusive), in tree order.
    pub fn elements_by_tag_name<'a>(
        &'a self,
        id: NodeId,
        name: &'a str,
    ) -> impl Iterator<Item = NodeId> + 'a {
        self.descendants(id)
            .filter(move |&n| self.is_element(n, name))
    }
}

/// The panic of [`Document::node`], out of line so that the inlined lookup stays small.
#[cold]
#[inline(never)]
#[track_caller]
fn stale_node(id: NodeId) -> ! {
    panic!("stale or foreign NodeId {id:?}")
}

/// Iterator over a node's children.
#[derive(Debug)]
pub struct Children<'a> {
    doc: &'a Document,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;
    #[inline]
    fn next(&mut self) -> Option<NodeId> {
        let cur = self.next?;
        self.next = self.doc.node(cur).next_sibling;
        Some(cur)
    }
}

/// Pre-order iterator over a subtree (iterative; deep trees cannot overflow the stack).
#[derive(Debug)]
pub struct Descendants<'a> {
    doc: &'a Document,
    root: NodeId,
    next: Option<NodeId>,
}

impl Iterator for Descendants<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let cur = self.next?;
        let n = self.doc.node(cur);
        self.next = if let Some(c) = n.first_child {
            Some(c)
        } else {
            let mut at = cur;
            loop {
                if at == self.root {
                    break None;
                }
                let a = self.doc.node(at);
                if let Some(s) = a.next_sibling {
                    break Some(s);
                }
                match a.parent {
                    Some(p) => at = p,
                    None => break None,
                }
            }
        };
        Some(cur)
    }
}

/// Iterator over a node's ancestors, nearest first.
#[derive(Debug)]
pub struct Ancestors<'a> {
    doc: &'a Document,
    next: Option<NodeId>,
}

impl Iterator for Ancestors<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let cur = self.next?;
        self.next = self.doc.node(cur).parent;
        Some(cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(doc: &mut Document, name: &str) -> NodeId {
        doc.create_element(name, vec![])
    }

    fn names(doc: &Document, it: impl Iterator<Item = NodeId>) -> Vec<String> {
        it.map(|n| match doc.data(n) {
            NodeData::Element(e) => e.name.clone(),
            NodeData::Text(t) => format!("\"{t}\""),
            NodeData::Comment(c) => format!("<!--{c}-->"),
            NodeData::ProcessingInstruction { target, data } => {
                format!("<?{target} {data}?>")
            }
            NodeData::Document => "#document".into(),
            NodeData::Doctype { name, .. } => format!("<!DOCTYPE {name}>"),
            NodeData::TemplateContents => "#content".into(),
            NodeData::ShadowRoot(_) => "#shadow".into(),
        })
        .collect()
    }

    #[test]
    fn build_and_traverse() {
        let mut d = Document::new();
        let html = el(&mut d, "HTML");
        let head = el(&mut d, "head");
        let body = el(&mut d, "body");
        let p = el(&mut d, "p");
        d.append_child(d.root(), html).unwrap();
        d.append_child(html, head).unwrap();
        d.append_child(html, body).unwrap();
        d.append_child(body, p).unwrap();
        d.append_text(p, "Hello, ");
        d.append_text(p, "world");
        assert_eq!(d.document_element(), Some(html));
        assert_eq!(d.head(), Some(head));
        assert_eq!(d.body(), Some(body));
        assert_eq!(d.children(p).count(), 1, "adjacent text is merged");
        assert_eq!(d.text_content(html), "Hello, world");
        assert_eq!(
            names(&d, d.descendants(d.root())),
            ["#document", "html", "head", "body", "p", "\"Hello, world\""]
        );
        assert_eq!(names(&d, d.ancestors(p)), ["body", "html", "#document"]);
    }

    #[test]
    fn insert_before_and_detach() {
        let mut d = Document::new();
        let ul = el(&mut d, "ul");
        let (a, b, c) = (el(&mut d, "a"), el(&mut d, "b"), el(&mut d, "c"));
        d.append_child(ul, a).unwrap();
        d.append_child(ul, c).unwrap();
        d.insert_before(ul, b, Some(c)).unwrap();
        assert_eq!(names(&d, d.children(ul)), ["a", "b", "c"]);
        d.detach(b);
        assert_eq!(names(&d, d.children(ul)), ["a", "c"]);
        assert_eq!(d.node(b).parent(), None);
        // Moving a node detaches it from its old place.
        d.append_child(ul, a).unwrap();
        assert_eq!(names(&d, d.children(ul)), ["c", "a"]);
        assert_eq!(d.node(ul).first_child(), Some(c));
        assert_eq!(d.node(ul).last_child(), Some(a));
        assert_eq!(d.prev_element_sibling(a), Some(c));
        // Inserting before itself is a no-op.
        d.insert_before(ul, a, Some(a)).unwrap();
        assert_eq!(names(&d, d.children(ul)), ["c", "a"]);
    }

    #[test]
    fn mutation_errors() {
        let mut d = Document::new();
        let a = el(&mut d, "a");
        let b = el(&mut d, "b");
        let c = el(&mut d, "c");
        d.append_child(a, b).unwrap();
        assert_eq!(d.append_child(b, a), Err(DomError::HierarchyRequest));
        assert_eq!(d.append_child(a, a), Err(DomError::HierarchyRequest));
        assert_eq!(d.insert_before(a, c, Some(c)), Err(DomError::NotFound));
        assert_eq!(d.append_child(a, d.root()), Err(DomError::InvalidNode));
    }

    #[test]
    fn attributes() {
        let e = ElementData::new(
            "DIV",
            vec![
                Attribute::new("ID", "main"),
                Attribute::new("class", " a  b\tc "),
                Attribute::new("id", "dup"),
            ],
        );
        assert_eq!(e.name, "div");
        assert_eq!(e.id(), Some("main"), "first duplicate wins");
        assert_eq!(e.classes().collect::<Vec<_>>(), ["a", "b", "c"]);
        assert!(e.has_class("b") && !e.has_class("d"));
        let mut e = e;
        e.set_attr("Title", "x");
        assert_eq!(e.attr("title"), Some("x"));
    }

    #[test]
    fn namespaces_and_foreign_attributes() {
        let mut d = Document::new();
        // An HTML name is lower-cased; a foreign name keeps its case.
        assert_eq!(ElementData::new("DIV", vec![]).name, "div");
        let svg = ElementData::new_in(Namespace::Svg, "foreignObject", vec![]);
        assert_eq!(svg.name, "foreignObject");
        assert_eq!(svg.namespace, Namespace::Svg);
        // Attributes carry a namespace prefix and a qualified name.
        let a = Attribute::adjusted(Some("xlink"), "href", "x");
        assert_eq!(a.qualified_name(), "xlink:href");
        assert!(a.matches("xlink:href") && a.matches("XLINK:HREF"));
        assert!(!a.matches("href"), "a prefixed attribute is not local");
        assert!(!a.matches("xlink:hrefé"), "non-ASCII names do not panic");
        let e = ElementData::new_in(Namespace::Svg, "g", vec![a]);
        assert_eq!(e.attr("xlink:href"), Some("x"));

        // Only HTML elements are the document element, head, body or a title.
        let foreign = d.create_element_in("html", Namespace::Svg, vec![]);
        d.append_child(d.root(), foreign).unwrap();
        assert_eq!(d.document_element(), None);
        assert!(!d.is_html_element(foreign));
        assert_eq!(d.namespace(foreign), Namespace::Svg);
        let html = el(&mut d, "html");
        d.append_child(d.root(), html).unwrap();
        assert_eq!(d.document_element(), Some(html));
        assert!(d.is_html_element(html));
    }

    #[test]
    fn processing_instruction_node() {
        let mut d = Document::new();
        let html = el(&mut d, "html");
        d.append_child(d.root(), html).unwrap();
        let pi = d.create_processing_instruction("target", "data");
        d.append_child(html, pi).unwrap();
        match d.data(pi) {
            NodeData::ProcessingInstruction { target, data } => {
                assert_eq!(target, "target");
                assert_eq!(data, "data");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(d.text_content(html), "", "a PI is not text");
        assert_eq!(names(&d, d.descendants(html)), ["html", "<?target data?>"]);
    }

    #[test]
    fn title_collapses_whitespace() {
        let mut d = Document::new();
        let html = el(&mut d, "html");
        let t = el(&mut d, "title");
        d.append_child(d.root(), html).unwrap();
        d.append_child(html, t).unwrap();
        d.append_text(t, "  Hello \n  Lodestone ");
        assert_eq!(d.title().as_deref(), Some("Hello Lodestone"));
    }

    #[test]
    fn template_contents_are_a_separate_fragment() {
        let mut d = Document::new();
        let html = el(&mut d, "html");
        let t = el(&mut d, "template");
        d.append_child(d.root(), html).unwrap();
        d.append_child(html, t).unwrap();
        let contents = d.create_template_contents();
        d.append_child(t, contents).unwrap();
        assert_eq!(d.template_contents(t), Some(contents));
        assert_eq!(d.template_contents(html), None, "not a template");
        let p = el(&mut d, "p");
        d.append_child(contents, p).unwrap();
        assert_eq!(
            d.template_contents(t),
            Some(contents),
            "still the first child"
        );
        assert_eq!(names(&d, d.children(t)), ["#content"]);
        assert_eq!(names(&d, d.descendants(t)), ["template", "#content", "p"]);
        assert!(d.in_template_contents(p));
        assert!(d.in_template_contents(contents));
        assert!(!d.in_template_contents(t));
        // A title inside template contents is not the document title.
        let title = el(&mut d, "title");
        d.append_child(contents, title).unwrap();
        d.append_text(title, "inside");
        assert_eq!(d.title(), None);
        let outer = el(&mut d, "title");
        d.append_child(html, outer).unwrap();
        d.append_text(outer, "outside");
        assert_eq!(d.title().as_deref(), Some("outside"));
    }

    #[test]
    fn deep_tree_does_not_overflow() {
        let mut d = Document::new();
        let mut parent = d.root();
        for _ in 0..100_000 {
            let n = el(&mut d, "div");
            d.append_child(parent, n).unwrap();
            parent = n;
        }
        assert_eq!(d.descendants(d.root()).count(), 100_001);
        assert_eq!(d.ancestors(parent).count(), 100_000);
    }

    #[test]
    fn set_attribute_adds_replaces_and_lowercases() {
        let mut d = Document::new();
        let e = el(&mut d, "div");
        assert!(d.set_attribute(e, "ID", "a"));
        assert_eq!(d.element(e).unwrap().attr("id"), Some("a"));
        assert_eq!(d.element(e).unwrap().attrs[0].name, "id");
        assert!(d.set_attribute(e, "id", "b"));
        assert!(d.set_attribute(e, "Class", "x  y"));
        let el_ref = d.element(e).unwrap();
        assert_eq!(el_ref.attrs.len(), 2);
        assert_eq!(el_ref.id(), Some("b"));
        assert!(el_ref.has_class("y"));
        assert!(d.set_attribute(e, "class", "z"));
        assert!(!d.element(e).unwrap().has_class("y"));
        assert!(d.element(e).unwrap().has_class("z"));
    }

    #[test]
    fn remove_attribute_cases() {
        let mut d = Document::new();
        let e = d.create_element(
            "svg",
            vec![
                Attribute::new("id", "a"),
                Attribute::adjusted(Some("xlink"), "href", "#x"),
            ],
        );
        assert!(!d.remove_attribute(e, "missing"));
        assert!(d.remove_attribute(e, "ID"));
        assert_eq!(d.element(e).unwrap().id(), None);
        assert!(!d.remove_attribute(e, "id"));
        assert!(d.remove_attribute(e, "XLINK:href"));
        assert!(d.element(e).unwrap().attrs.is_empty());
    }

    #[test]
    fn attribute_methods_reject_non_elements() {
        let mut d = Document::new();
        let t = d.create_text("x");
        let root = d.root();
        for n in [t, root] {
            assert!(!d.set_attribute(n, "id", "a"));
            assert!(!d.remove_attribute(n, "id"));
            assert!(!d.merge_attrs_if_absent(n, vec![("a".into(), "b".into())], 8));
        }
        assert_eq!(d.data(t), &NodeData::Text("x".into()));
    }

    #[test]
    fn merge_attrs_keeps_existing_and_honours_cap() {
        let mut d = Document::new();
        let e = d.create_element("div", vec![Attribute::new("a", "1")]);
        let add = vec![
            ("A".to_string(), "2".to_string()),
            ("b".to_string(), "3".to_string()),
            ("c".to_string(), "4".to_string()),
        ];
        assert!(d.merge_attrs_if_absent(e, add, 2));
        let el_ref = d.element(e).unwrap();
        assert_eq!(el_ref.attr("a"), Some("1"));
        assert_eq!(el_ref.attr("b"), Some("3"));
        assert_eq!(el_ref.attr("c"), None);
    }

    #[test]
    fn set_text_on_text_and_comment() {
        let mut d = Document::new();
        let t = d.create_text("old");
        let c = d.create_comment("old");
        assert!(d.set_text(t, "new"));
        assert!(d.set_text(c, String::from("c2")));
        assert_eq!(d.data(t), &NodeData::Text("new".into()));
        assert_eq!(d.data(c), &NodeData::Comment("c2".into()));
        assert_eq!(d.node(t).data(), d.data(t));
    }

    #[test]
    fn set_text_rejects_other_kinds() {
        let mut d = Document::new();
        let e = el(&mut d, "p");
        let dt = d.create_doctype("html", "", "");
        let root = d.root();
        for n in [e, dt, root] {
            let before = d.data(n).clone();
            assert!(!d.set_text(n, "x"));
            assert!(!d.append_text_data(n, "x"));
            assert_eq!(d.data(n), &before);
        }
    }

    #[test]
    fn cdata_sections_are_marked_text_and_keep_their_data_apart() {
        let mut d = Document::new();
        let c = d.create_cdata_section("a");
        assert!(d.is_cdata_section(c));
        assert!(!d.append_text_data(c, "b"));
        assert!(d.set_text(c, "b"));
        let mut other = Document::new();
        let moved = other.take_node(&mut d, c).unwrap();
        assert!(other.is_cdata_section(moved) && !d.is_cdata_section(c));
        let pi = d.create_processing_instruction("t", "d");
        assert!(d.set_text(pi, "x") && !d.is_cdata_section(pi));
    }

    #[test]
    fn append_text_data_extends_text_only() {
        let mut d = Document::new();
        let t = d.create_text("a");
        let c = d.create_comment("a");
        assert!(d.append_text_data(t, "b"));
        assert_eq!(d.data(t), &NodeData::Text("ab".into()));
        assert!(!d.append_text_data(c, "b"));
        assert_eq!(d.data(c), &NodeData::Comment("a".into()));
    }

    fn tree() -> (Document, NodeId, NodeId, NodeId) {
        let mut d = Document::new();
        let html = el(&mut d, "html");
        let body = el(&mut d, "body");
        let p = el(&mut d, "p");
        d.append_child(d.root(), html).unwrap();
        d.append_child(html, body).unwrap();
        d.append_child(body, p).unwrap();
        (d, html, body, p)
    }

    #[test]
    fn log_is_off_until_enabled() {
        let (mut d, _, body, p) = tree();
        assert!(!d.mutation_log_enabled());
        d.set_attribute(p, "class", "a");
        d.append_text(p, "x");
        d.detach(p);
        d.append_child(body, p).unwrap();
        assert!(!d.has_pending_mutations());
        assert_eq!(d.take_mutations(), MutationBatch::default());
    }

    #[test]
    fn mutation_methods_log_records() {
        let (mut d, _, body, p) = tree();
        d.enable_mutation_log();
        assert!(d.set_attribute(p, "CLASS", "a"));
        assert!(
            d.set_attribute(p, "class", "a"),
            "same value: ok, no record"
        );
        assert!(d.remove_attribute(p, "class"));
        assert!(!d.remove_attribute(p, "class"), "absent: false, no record");
        let t = d.create_text("hi");
        d.append_child(p, t).unwrap();
        assert!(d.set_text(t, "yo"));
        assert!(d.set_text(t, "yo"), "same text: ok, no record");
        d.detach(p);
        d.insert_before(body, p, None).unwrap();
        let b = d.take_mutations();
        assert!(!b.overflowed);
        assert_eq!(
            b.records,
            vec![
                Mutation::Attribute {
                    node: p,
                    name: "class".into()
                },
                Mutation::Attribute {
                    node: p,
                    name: "class".into()
                },
                Mutation::Children {
                    parent: p,
                    added: vec![t],
                    removed: vec![],
                    gaps: vec![],
                },
                Mutation::Text { node: t },
                Mutation::Children {
                    parent: body,
                    added: vec![],
                    removed: vec![p],
                    gaps: vec![None],
                },
                Mutation::Children {
                    parent: body,
                    added: vec![p],
                    removed: vec![],
                    gaps: vec![],
                },
            ]
        );
        assert!(!d.has_pending_mutations(), "taking starts a new log");
    }

    #[test]
    fn moving_a_node_logs_old_and_new_parent() {
        let (mut d, html, body, p) = tree();
        d.enable_mutation_log();
        d.append_child(html, p).unwrap();
        let b = d.take_mutations();
        assert_eq!(
            b.records,
            vec![
                Mutation::Children {
                    parent: body,
                    added: vec![],
                    removed: vec![p],
                    gaps: vec![None],
                },
                Mutation::Children {
                    parent: html,
                    added: vec![p],
                    removed: vec![],
                    gaps: vec![],
                },
            ]
        );
    }

    #[test]
    fn failed_mutations_log_nothing() {
        let (mut d, html, _, p) = tree();
        d.enable_mutation_log();
        assert_eq!(d.append_child(p, p), Err(DomError::HierarchyRequest));
        assert_eq!(d.append_child(p, html), Err(DomError::HierarchyRequest));
        assert_eq!(d.append_child(p, d.root()), Err(DomError::InvalidNode));
        assert!(!d.set_text(p, "x"));
        assert!(!d.set_attribute(d.root(), "a", "b"));
        d.detach(html);
        d.detach(html); // second detach: no parent
        assert_eq!(d.take_mutations().records.len(), 1, "only the first detach");
    }

    #[test]
    fn a_long_log_is_compacted() {
        let (mut d, html, body, p) = tree();
        d.enable_mutation_log();
        let cap = d.mutation_log_cap();
        assert_eq!(cap, MIN_MUTATION_LOG_CAP);
        for i in 0..cap {
            d.set_attribute(p, "data-i", i.to_string());
        }
        assert_eq!(d.take_mutations().records.len(), cap, "the cap still fits");
        // The same few changes again and again.
        for i in 0..cap {
            d.set_attribute(p, "data-i", format!("v{i}"));
            d.set_attribute(p, "data-j", format!("v{i}"));
            d.detach(p);
            d.append_child(html, p).unwrap();
            d.append_child(body, p).unwrap();
        }
        let mut b = d.take_mutations();
        assert!(!b.overflowed);
        assert!(b.records.len() <= cap, "{}", b.records.len());
        d.compact_mutations(&mut b);
        let name = |n: &str| Mutation::Attribute {
            node: p,
            name: n.into(),
        };
        let children = |parent, added: &[NodeId], removed: &[NodeId]| Mutation::Children {
            parent,
            added: added.to_vec(),
            removed: removed.to_vec(),
            // It is the last each time.
            gaps: removed.iter().map(|_| None).collect(),
        };
        assert_eq!(b.records.len(), 4, "{:?}", b.records);
        assert!(b.records.contains(&name("data-i")));
        assert!(b.records.contains(&name("data-j")));
        assert!(b.records.contains(&children(html, &[p], &[p])));
        assert!(b.records.contains(&children(body, &[p], &[p])));
        // A record without nodes says something else than one with them.
        let mut b = MutationBatch {
            records: vec![children(body, &[], &[]), children(body, &[p], &[])],
            overflowed: false,
        };
        let same = b.clone();
        d.compact_mutations(&mut b);
        assert_eq!(b, same);
        // Nor does one state say what another does.
        let state = |what| Mutation::State { node: p, what };
        let (hover, focus) = (state(States::HOVER), state(States::FOCUS));
        let mut b = MutationBatch {
            records: vec![hover.clone(), focus.clone(), hover.clone(), focus.clone()],
            overflowed: false,
        };
        d.compact_mutations(&mut b);
        assert_eq!(b.records, [hover, focus]);
    }

    #[test]
    fn log_overflow_collapses() {
        let (mut d, _, body, p) = tree();
        d.enable_mutation_log();
        let nodes: Vec<_> = (0..100)
            .map(|_| {
                let n = d.create_element("i", vec![]);
                d.append_child(body, n).unwrap();
                n
            })
            .collect();
        let most = MAX_LOG_CAPS * d.mutation_log_cap();
        for i in 0..=2 * most {
            d.set_attribute(nodes[i % 100], &format!("data-{}", i / 100), "");
        }
        let b = d.take_mutations();
        assert!(b.overflowed);
        assert!(b.records.is_empty(), "memory is released on overflow");
        assert!(!d.has_pending_mutations());
        d.set_attribute(p, "x", "y");
        assert_eq!(d.take_mutations().records.len(), 1, "logging resumes");
    }

    #[test]
    fn log_cap_grows_with_the_document() {
        let mut d = Document::new();
        for _ in 0..20_000 {
            el(&mut d, "i");
        }
        assert_eq!(d.mutation_log_cap(), d.len() / 2);
    }

    #[test]
    fn bad_ids_never_panic() {
        let (mut d, _, _, p) = tree();
        let (mut other, ..) = tree();
        for _ in 0..50 {
            el(&mut other, "x");
        }
        let far = other.id_at(other.len() - 1).unwrap();
        assert!(d.get(far).is_none());
        assert!(d.id_at(d.len()).is_none());
        assert_eq!(d.id_at(p.index()), Some(p));
        assert!(!d.set_attribute(far, "a", "b"));
        assert!(!d.remove_attribute(far, "a"));
        assert!(!d.set_text(far, "x"));
        assert!(!d.append_text_data(far, "x"));
        assert!(!d.merge_attrs_if_absent(far, [], 8));
        d.detach(far);
        assert_eq!(d.append_child(p, far), Err(DomError::NotFound));
        assert_eq!(d.append_child(far, p), Err(DomError::NotFound));
        let fresh = el(&mut d, "b");
        assert_eq!(
            d.insert_before(p, fresh, Some(far)),
            Err(DomError::NotFound)
        );
    }

    // ---- generations, the free list and collection ----

    #[test]
    fn a_stale_id_reads_none_and_a_reused_slot_has_a_new_generation() {
        let (mut d, _, _, p) = tree();
        let child = el(&mut d, "i");
        d.append_child(p, child).unwrap();
        d.detach(child);
        assert!(
            d.get(child).is_some(),
            "detached nodes live until collected"
        );
        assert_eq!(d.collect(), 1);
        assert!(d.get(child).is_none());
        assert!(!d.contains(child));
        assert!(d.id_at(child.index()).is_none(), "the slot is free");
        assert!(!d.set_attribute(child, "a", "b"));
        assert!(d.element(child).is_none());
        let reused = el(&mut d, "u");
        assert_eq!(
            reused.index(),
            child.index(),
            "the free list is popped first"
        );
        assert_ne!(reused, child);
        assert_eq!(reused.generation(), child.generation() + 1);
        assert!(
            d.get(child).is_none(),
            "the old id never names the new node"
        );
        assert!(d.is_element(reused, "u"));
        assert_eq!(d.id_at(reused.index()), Some(reused));
    }

    #[test]
    #[should_panic(expected = "stale")]
    fn node_panics_on_a_stale_id() {
        let mut d = Document::new();
        let a = el(&mut d, "a");
        d.collect();
        d.node(a);
    }

    #[test]
    fn collect_frees_whole_unpinned_detached_subtrees_only() {
        let (mut d, _, _, p) = tree();
        let before = d.live_count();
        let outer = el(&mut d, "section");
        let inner = el(&mut d, "em");
        let text = d.create_text("t");
        d.append_child(outer, inner).unwrap();
        d.append_child(inner, text).unwrap();
        // Attached nodes are never freed, whatever the candidate list says.
        let attached = el(&mut d, "b");
        d.append_child(p, attached).unwrap();
        assert_eq!(d.collect(), 3);
        assert!(d.get(outer).is_none() && d.get(inner).is_none() && d.get(text).is_none());
        assert!(d.get(attached).is_some());
        assert_eq!(d.live_count(), before + 1);
        assert_eq!(d.collect(), 0);
        assert!(d.get(d.root()).is_some());
    }

    #[test]
    fn detached_script_images_are_weak_bounded_and_exclude_template_contents() {
        let mut d = Document::new();
        let template = d.create_template_contents();
        let mut ids = vec![];
        for _ in 0..129 {
            let n = el(&mut d, "img");
            assert!(d.pin(n));
            d.track_script_image(n);
            ids.push(n);
        }
        assert_eq!(d.detached_image_candidates().count(), 128);
        d.append_child(template, ids[0]).unwrap();
        assert_eq!(d.detached_image_candidates().next(), Some(ids[1]));
        assert!(d.unpin(ids[1]));
        d.collect();
        assert!(d.get(ids[1]).is_none());
        let replacement = el(&mut d, "img");
        assert!(d.pin(replacement));
        assert!(!d.detached_image_candidates().any(|n| n == replacement));
        d.track_script_image(replacement);
        assert_eq!(d.detached_image_candidates().last(), Some(replacement));
    }

    #[test]
    fn pinned_components_survive_and_are_collected_after_the_unpin() {
        let (mut d, _, _, _) = tree();
        let outer = el(&mut d, "section");
        let inner = el(&mut d, "em");
        d.append_child(outer, inner).unwrap();
        // A pin on any node keeps the whole detached component.
        assert!(d.pin(inner));
        assert!(d.pin(inner));
        assert_eq!(d.collect(), 0);
        assert!(d.get(outer).is_some() && d.get(inner).is_some());
        assert!(d.unpin(inner));
        assert_eq!(d.collect(), 0, "still pinned once");
        assert!(d.unpin(inner));
        assert!(!d.unpin(inner));
        assert_eq!(d.collect(), 2);
        assert!(d.get(inner).is_none());
        assert!(!d.pin(inner), "a stale id cannot be pinned");
    }

    /// The two ways to find what is held give the same.
    #[test]
    fn held_components_are_found_from_either_side() {
        let mut d = Document::new();
        let mut roots = Vec::new();
        for i in 0..12 {
            let root = d.create_element("div", vec![]);
            let inner = d.create_element("p", vec![]);
            let text = d.create_text("x");
            d.append_child(root, inner).unwrap();
            d.append_child(inner, text).unwrap();
            if i % 4 < 2 {
                assert!(d.pin(if i % 4 == 0 { root } else { text }));
            }
            roots.push(root);
        }
        let main = d.create_element("html", vec![]);
        d.append_child(d.root(), main).unwrap();
        for _ in 0..40 {
            let e = d.create_element("b", vec![]);
            d.append_child(main, e).unwrap();
            d.pin(e);
        }
        let others: NodeSet = [roots[2]].into_iter().collect();
        let among = d.held_among(&roots, &others).expect("few enough");
        let mut all = d.held_roots(&others);
        all.remove(&d.root());
        assert_eq!(among, all);
        assert_eq!(among.len(), 7);
        assert_eq!(d.collect_keeping(&[roots[2]]), 15);
        assert_eq!(d.collect(), 3);
    }

    #[test]
    fn keep_hover_active_and_focus_keep_their_component() {
        let mut d = Document::new();
        let [a, b, c, k] = [(); 4].map(|_| el(&mut d, "x"));
        d.set_hover(Some(a));
        d.set_active(Some(b));
        d.set_focus(Some(c), false);
        assert_eq!(d.collect_keeping(&[k]), 0);
        d.set_hover(None);
        d.set_active(None);
        d.set_focus(None, false);
        assert_eq!(d.collect_keeping(&[k]), 3);
        assert!(d.get(k).is_some());
        assert_eq!(d.collect(), 1);
    }

    #[test]
    fn moving_a_hover_target_logs_the_ancestor_chains() {
        let (mut d, html, body, p) = tree();
        let x = el(&mut d, "x");
        d.append_child(p, x).unwrap();
        d.enable_mutation_log();
        d.set_hover(Some(x));
        // Hovering logs the chain `:hover` matches: the target and its ancestors.
        let b = d.take_mutations();
        assert_eq!(
            b.records,
            vec![
                Mutation::State {
                    node: x,
                    what: States::HOVER
                },
                Mutation::State {
                    node: p,
                    what: States::HOVER
                },
                Mutation::State {
                    node: body,
                    what: States::HOVER
                },
                Mutation::State {
                    node: html,
                    what: States::HOVER
                },
                Mutation::State {
                    node: d.root(),
                    what: States::HOVER
                },
            ]
        );
        // Moving the hovered node under `html` logs the chain it leaves and the one it
        // enters, so every subtree whose `:hover` matching changes is restyled.
        d.append_child(html, x).unwrap();
        let b = d.take_mutations();
        assert_eq!(
            b.records,
            vec![
                Mutation::State {
                    node: x,
                    what: States::HOVER
                },
                Mutation::State {
                    node: p,
                    what: States::HOVER
                },
                Mutation::State {
                    node: body,
                    what: States::HOVER
                },
                Mutation::State {
                    node: html,
                    what: States::HOVER
                },
                Mutation::State {
                    node: d.root(),
                    what: States::HOVER
                },
                Mutation::Children {
                    parent: p,
                    added: vec![],
                    removed: vec![x],
                    gaps: vec![None],
                },
                Mutation::Children {
                    parent: html,
                    added: vec![x],
                    removed: vec![],
                    gaps: vec![],
                },
                Mutation::State {
                    node: x,
                    what: States::HOVER
                },
                Mutation::State {
                    node: html,
                    what: States::HOVER
                },
                Mutation::State {
                    node: d.root(),
                    what: States::HOVER
                },
            ]
        );
        // Detaching it logs the chain it leaves too.
        d.detach(x);
        let b = d.take_mutations();
        assert_eq!(
            b.records,
            vec![
                Mutation::State {
                    node: x,
                    what: States::HOVER
                },
                Mutation::State {
                    node: html,
                    what: States::HOVER
                },
                Mutation::State {
                    node: d.root(),
                    what: States::HOVER
                },
                Mutation::Children {
                    parent: html,
                    added: vec![],
                    removed: vec![x],
                    gaps: vec![None],
                },
            ]
        );
    }

    #[test]
    fn a_node_moved_into_the_tree_is_not_freed() {
        let (mut d, _, _, p) = tree();
        let n = el(&mut d, "n");
        d.append_child(p, n).unwrap();
        d.detach(n);
        d.append_child(p, n).unwrap();
        assert_eq!(d.collect(), 0);
        assert!(d.get(n).is_some());
    }

    #[test]
    fn collect_waits_for_unread_mutations() {
        let (mut d, _, _, p) = tree();
        d.enable_mutation_log();
        let n = el(&mut d, "n");
        d.append_child(p, n).unwrap();
        d.detach(n);
        assert!(d.has_pending_mutations());
        assert_eq!(d.collect(), 0, "the records name the node");
        d.take_mutations();
        assert_eq!(d.collect(), 1);
    }

    #[test]
    fn slots_stay_bounded_under_a_remove_insert_loop() {
        let (mut d, _, _, p) = tree();
        let start = d.len();
        for i in 0..100_000 {
            let n = el(&mut d, "n");
            let t = d.create_text("t");
            d.append_child(n, t).unwrap();
            d.append_child(p, n).unwrap();
            d.detach(n);
            if i % 16 == 0 {
                d.collect();
            }
        }
        d.collect();
        assert!(
            d.len() <= start + 64,
            "{} slots after 100000 rounds",
            d.len()
        );
        assert_eq!(d.live_count(), start);
        assert!(d.free_slots() <= d.len());
        // The candidate list does not grow either, even without a collection.
        for _ in 0..100_000 {
            let n = el(&mut d, "n");
            d.append_child(p, n).unwrap();
            d.detach(n);
        }
        assert!(d.candidates.len() <= 2 * d.len() + 2 * MIN_CANDIDATE_PRUNE);
        d.collect();
        assert_eq!(d.live_count(), start);
        assert!(d.len() <= start + 100_064);
    }

    #[test]
    fn a_wrapped_generation_retires_the_slot() {
        let mut d = Document::new();
        let first = el(&mut d, "a");
        assert_eq!(d.collect(), 1);
        // The slot is on its last generation when the next node takes it.
        d.nodes[first.index()].generation = u32::MAX;
        let a = el(&mut d, "a");
        assert_eq!((a.index(), a.generation()), (first.index(), u32::MAX));
        assert_eq!(d.collect(), 1);
        assert!(d.get(a).is_none());
        assert_eq!(d.free_slots(), 0, "retired, not reusable");
        let b = el(&mut d, "b");
        assert_ne!(b.index(), a.index());
        assert!(d.id_at(a.index()).is_none());
    }

    #[test]
    fn form_state_of_freed_controls_is_dropped() {
        let mut d = Document::new();
        let input = d.create_element("input", vec![Attribute::new("type", "text")]);
        assert!(d.set_control_value(input, "typed"));
        assert_eq!(d.collect_keeping(&[input]), 0);
        assert_eq!(forms::current_text(&d, input), "typed");
        assert_eq!(d.collect(), 1);
        let again = d.create_element("input", vec![Attribute::new("type", "text")]);
        assert_eq!(again.index(), input.index());
        assert_eq!(forms::current_text(&d, again), "", "no inherited value");
    }

    #[test]
    fn unpaired_surrogates_stay_in_a_side_table_off_the_layout_view() {
        let mut d = Document::new();
        let ordinary = d.create_text("plain");
        assert!(
            d.data_utf16(ordinary).is_none(),
            "no side entry for well-formed text"
        );
        let lone = d.create_text_utf16(&[0xD800]);
        assert_eq!(d.data(lone), &NodeData::Text("\u{FFFD}".into()));
        assert_eq!(d.data_utf16(lone), Some(&[0xD800][..]));
        // Joining a low surrogate into a pair yields well-formed text and drops the entry.
        assert!(d.set_text_utf16(lone, &[0xD800, 0xDC00], 0, 1, 1));
        assert_eq!(d.data(lone), &NodeData::Text("𐀀".into()));
        assert!(d.data_utf16(lone).is_none());
        // A Rust string replaces exact data and drops any old side entry.
        assert!(d.set_text_utf16(lone, &[0xD800], 0, 2, 1));
        assert!(d.set_text(lone, "x"));
        assert!(d.data_utf16(lone).is_none());
        // Appending to affected text keeps the exact units.
        let c = d.create_text_utf16(&[0xD83C]);
        assert!(d.append_text_data(c, "!"));
        assert_eq!(d.data_utf16(c), Some(&[0xD83C, 0x21][..]));
        assert_eq!(d.data(c), &NodeData::Text("\u{FFFD}!".into()));
        // Moving a node between documents carries its side entry.
        let mut other = Document::new();
        let moved = other.take_node(&mut d, c).unwrap();
        assert!(d.data_utf16(c).is_none());
        assert_eq!(other.data_utf16(moved), Some(&[0xD83C, 0x21][..]));
        // Freeing a detached component drops the entry.
        assert_eq!(other.collect(), 1);
        assert!(other.data_utf16(moved).is_none());
    }

    #[test]
    fn debug_output_shows_the_generation_only_when_it_matters() {
        let mut d = Document::new();
        let a = el(&mut d, "a");
        assert_eq!(format!("{a:?}"), "#1");
        d.collect();
        let b = el(&mut d, "b");
        assert_eq!(format!("{b:?}"), "#1g1");
    }

    #[test]
    fn handler_attributes_are_noticed_however_they_come() {
        let mut d = Document::new();
        let a = el(&mut d, "a");
        assert!(!d.may_have_handlers(&["onwheel", "onclick"]));
        d.set_attribute(a, "onWheel", "x()");
        assert!(d.may_have_handlers(&["onwheel"]));
        assert!(!d.may_have_handlers(&["onclick"]));
        let on = Attribute::new("onclick", "y()");
        let b = d.create_element("b", vec![on]);
        assert!(d.may_have_handlers(&["onkeydown", "onclick"]));
        // The names of another document come along.
        let mut other = Document::new();
        other.take_node(&mut d, b).unwrap();
        assert!(other.may_have_handlers(&["onclick"]));
        // Too many are not told apart.
        for i in 0..MAX_HANDLER_NAMES {
            d.set_attribute(a, &format!("on{i}"), "");
        }
        assert!(d.may_have_handlers(&["onkeydown"]));
        assert!(d.had_handlers.len() <= MAX_HANDLER_NAMES + 1);
    }
}
