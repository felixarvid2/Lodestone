//! The Lodestone document object model.
//!
//! Nodes live in an arena owned by [`Document`] and are addressed by [`NodeId`].
//! A node removed from the tree stays in the arena (detached) so that ids held
//! elsewhere never dangle; it can be re-inserted. There is no garbage collection
//! of detached nodes yet.
//!
//! Every element carries a [`Namespace`]. HTML element and attribute names are
//! stored lower-cased; a name in another namespace keeps the case it is given
//! (the HTML parser applies the tag-name and attribute adjustments first).

use std::borrow::Cow;
use std::fmt;

/// Index of a node inside its [`Document`]'s arena.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct NodeId(u32);

impl NodeId {
    /// Position of the node in the arena; stable for the life of the document.
    /// Useful for side tables (`Vec<T>` indexed by node).
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl fmt::Debug for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// The namespace of an element (the DOM's "namespace").
///
/// The HTML parser creates HTML elements in [`Namespace::Html`] and foreign
/// content (`svg`, `math` and their descendants) in the other namespaces.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Namespace {
    /// The HTML namespace, `http://www.w3.org/1999/xhtml`.
    #[default]
    Html,
    /// The SVG namespace, `http://www.w3.org/2000/svg`.
    Svg,
    /// The MathML namespace, `http://www.w3.org/1998/Math/MathML`.
    MathMl,
}

/// One attribute of an element. `name` is the local name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    /// Namespace prefix (`xlink`, `xml` or `xmlns`) from the parser's foreign
    /// attribute adjustments; `None` for an unprefixed attribute.
    pub prefix: Option<String>,
    /// Local name. Lower-case for an HTML element; a foreign name keeps the
    /// case the parser adjusted it to.
    pub name: String,
    pub value: String,
}

impl Attribute {
    /// An unprefixed attribute, whose name is kept as given. The parser
    /// lower-cases HTML attribute names; [`ElementData::new_in`] also lower-cases
    /// them for an HTML element.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Attribute {
            prefix: None,
            name: name.into(),
            value: value.into(),
        }
    }

    /// An attribute with a namespace prefix, as the parser's foreign attribute
    /// adjustments produce it (`xlink:href` becomes prefix `xlink`, local name
    /// `href`). Names are kept as given.
    pub fn new_with_prefix(
        prefix: impl Into<String>,
        name: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        Attribute {
            prefix: Some(prefix.into()),
            name: name.into(),
            value: value.into(),
        }
    }

    /// The qualified name (`prefix:local`), as written in the source.
    pub fn qualified_name(&self) -> Cow<'_, str> {
        match &self.prefix {
            Some(prefix) => Cow::Owned(format!("{prefix}:{}", self.name)),
            None => Cow::Borrowed(self.name.as_str()),
        }
    }
}

/// True if the two attributes have the same qualified name under the name rules
/// of `namespace`: ASCII case-insensitive for HTML, exact otherwise.
fn same_name(a: &Attribute, b: &Attribute, namespace: Namespace) -> bool {
    let (a, b) = (a.qualified_name(), b.qualified_name());
    if namespace == Namespace::Html {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

/// Data carried by an element node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementData {
    /// The element's namespace.
    pub namespace: Namespace,
    /// Local name, e.g. `"div"`. Lower-case in the HTML namespace; in another
    /// namespace it keeps the case the parser adjusted it to (`"foreignObject"`).
    pub name: String,
    /// Attributes in source order, without duplicates (first one wins, as in HTML).
    pub attrs: Vec<Attribute>,
}

impl ElementData {
    /// An HTML element.
    pub fn new(name: impl Into<String>, attrs: Vec<Attribute>) -> Self {
        Self::new_in(Namespace::Html, name, attrs)
    }

    /// An element in `namespace`. HTML names are lower-cased; a name in another
    /// namespace is kept as given, because the parser has already applied the
    /// tag-name and attribute adjustments.
    pub fn new_in(namespace: Namespace, name: impl Into<String>, attrs: Vec<Attribute>) -> Self {
        let mut name = name.into();
        if namespace == Namespace::Html {
            name.make_ascii_lowercase();
        }
        let mut out: Vec<Attribute> = Vec::with_capacity(attrs.len());
        for mut a in attrs {
            if namespace == Namespace::Html {
                a.name.make_ascii_lowercase();
            }
            if !out.iter().any(|b| same_name(&a, b, namespace)) {
                out.push(a);
            }
        }
        ElementData {
            namespace,
            name,
            attrs: out,
        }
    }

    /// The position of the attribute whose qualified name is `name`. Matching
    /// is ASCII case-insensitive for an HTML element and exact otherwise.
    fn position_of(&self, name: &str) -> Option<usize> {
        let html = self.namespace == Namespace::Html;
        self.attrs.iter().position(|a| {
            let qualified = a.qualified_name();
            if html {
                qualified.eq_ignore_ascii_case(name)
            } else {
                qualified == name
            }
        })
    }

    /// Value of the attribute `name` (case-insensitive for an HTML element).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.position_of(name).map(|i| self.attrs[i].value.as_str())
    }

    /// Sets or replaces an attribute. For a foreign element a `prefix:local`
    /// name is stored with its prefix.
    pub fn set_attr(&mut self, name: &str, value: impl Into<String>) {
        if let Some(i) = self.position_of(name) {
            self.attrs[i].value = value.into();
            return;
        }
        let value = value.into();
        let attr = if self.namespace == Namespace::Html {
            Attribute {
                prefix: None,
                name: name.to_ascii_lowercase(),
                value,
            }
        } else if let Some((prefix, local)) = name.split_once(':')
            && !prefix.is_empty()
            && !local.is_empty()
        {
            Attribute {
                prefix: Some(prefix.to_string()),
                name: local.to_string(),
                value,
            }
        } else {
            Attribute {
                prefix: None,
                name: name.to_string(),
                value,
            }
        };
        self.attrs.push(attr);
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
        self.classes().any(|c| c == class)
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
}

/// A node and its tree links.
#[derive(Clone, Debug)]
pub struct Node {
    pub data: NodeData,
    parent: Option<NodeId>,
    first_child: Option<NodeId>,
    last_child: Option<NodeId>,
    prev_sibling: Option<NodeId>,
    next_sibling: Option<NodeId>,
}

impl Node {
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

/// A document: the arena of nodes plus its root (the document node).
#[derive(Clone, Debug)]
pub struct Document {
    nodes: Vec<Node>,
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
            nodes: vec![Self::raw(NodeData::Document)],
        }
    }

    fn raw(data: NodeData) -> Node {
        Node {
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
        NodeId(0)
    }

    /// Number of nodes in the arena (attached or not). Valid indices are `0..len()`.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Always false: a document has at least its document node.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Panics if `id` does not belong to this document.
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    pub fn data(&self, id: NodeId) -> &NodeData {
        &self.node(id).data
    }

    pub fn data_mut(&mut self, id: NodeId) -> &mut NodeData {
        &mut self.nodes[id.index()].data
    }

    pub fn element(&self, id: NodeId) -> Option<&ElementData> {
        match self.data(id) {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut ElementData> {
        match self.data_mut(id) {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    /// True if `id` is an element with local name `name` (case-insensitive).
    pub fn is_element(&self, id: NodeId, name: &str) -> bool {
        self.element(id)
            .is_some_and(|e| e.name.eq_ignore_ascii_case(name))
    }

    /// True if `id` is an element in the HTML namespace.
    pub fn is_html_element(&self, id: NodeId) -> bool {
        self.namespace(id) == Some(Namespace::Html)
    }

    /// The namespace of element `id`, or `None` if `id` is not an element.
    pub fn namespace(&self, id: NodeId) -> Option<Namespace> {
        self.element(id).map(|e| e.namespace)
    }

    fn push(&mut self, data: NodeData) -> NodeId {
        let id = NodeId(u32::try_from(self.nodes.len()).expect("too many DOM nodes"));
        self.nodes.push(Self::raw(data));
        id
    }

    /// Creates a detached HTML element.
    pub fn create_element(&mut self, name: &str, attrs: Vec<Attribute>) -> NodeId {
        self.push(NodeData::Element(ElementData::new(name, attrs)))
    }

    /// Creates a detached element in `namespace`. The HTML parser uses this for
    /// foreign content; a name outside the HTML namespace keeps its case.
    pub fn create_element_in(
        &mut self,
        namespace: Namespace,
        name: &str,
        attrs: Vec<Attribute>,
    ) -> NodeId {
        self.push(NodeData::Element(ElementData::new_in(
            namespace, name, attrs,
        )))
    }

    /// Creates a detached text node.
    pub fn create_text(&mut self, text: impl Into<String>) -> NodeId {
        self.push(NodeData::Text(text.into()))
    }

    /// Creates a detached comment node.
    pub fn create_comment(&mut self, text: impl Into<String>) -> NodeId {
        self.push(NodeData::Comment(text.into()))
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

    /// Removes `id` from its parent. The node (and its subtree) stays in the arena.
    /// Detaching a node without a parent does nothing.
    pub fn detach(&mut self, id: NodeId) {
        let (parent, prev, next) = {
            let n = self.node(id);
            (n.parent, n.prev_sibling, n.next_sibling)
        };
        let Some(parent) = parent else { return };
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
        if child == self.root() {
            return Err(DomError::InvalidNode);
        }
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
            if self.node(r).parent != Some(parent) {
                return Err(DomError::NotFound);
            }
            if r == child {
                return Ok(());
            }
        }
        self.detach(child);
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
        Ok(())
    }

    /// Appends text to `parent`: merged into the last child if that is a text node,
    /// otherwise a new text node is created. This is what an HTML parser needs.
    pub fn append_text(&mut self, parent: NodeId, text: &str) {
        if let Some(last) = self.node(parent).last_child
            && let NodeData::Text(t) = &mut self.nodes[last.index()].data
        {
            t.push_str(text);
            return;
        }
        let t = self.create_text(text);
        self.append_child(parent, t)
            .expect("a fresh text node can always be appended");
    }

    /// The children of `id`, in order.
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

    /// The concatenated text of all text-node descendants.
    pub fn text_content(&self, id: NodeId) -> String {
        let mut s = String::new();
        for d in self.descendants(id) {
            if let NodeData::Text(t) = self.data(d) {
                s.push_str(t);
            }
        }
        s
    }

    /// The first HTML child element of `parent` named `name`.
    pub fn child_element(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.children(parent)
            .find(|&c| self.is_html_element(c) && self.is_element(c, name))
    }

    /// The document element: the first HTML element child of the document node.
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
    /// inside template contents, with whitespace collapsed and trimmed, as the
    /// HTML standard specifies. A foreign `title` (in SVG) does not count.
    pub fn title(&self) -> Option<String> {
        let t = self.descendants(self.root()).find(|&n| {
            self.is_html_element(n) && self.is_element(n, "title") && !self.in_template_contents(n)
        })?;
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

/// Iterator over a node's children.
#[derive(Debug)]
pub struct Children<'a> {
    doc: &'a Document,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;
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
        assert_eq!(
            e.attr("TITLE"),
            Some("x"),
            "HTML names are case-insensitive"
        );
    }

    #[test]
    fn foreign_elements_keep_their_case() {
        let mut d = Document::new();
        let svg = d.create_element_in(Namespace::Svg, "svg", vec![]);
        let fo = d.create_element_in(Namespace::Svg, "foreignObject", vec![]);
        let math = d.create_element_in(Namespace::MathMl, "math", vec![]);
        assert_eq!(d.namespace(svg), Some(Namespace::Svg));
        assert_eq!(d.namespace(math), Some(Namespace::MathMl));
        assert!(!d.is_html_element(svg));
        assert!(!d.is_html_element(math));
        assert_eq!(d.element(fo).unwrap().name, "foreignObject");
        assert_eq!(d.namespace(d.root()), None, "the document node");
        // An HTML name is still lower-cased in `create_element`.
        let div = el(&mut d, "DIV");
        assert_eq!(d.element(div).unwrap().name, "div");
        assert!(d.is_html_element(div));
    }

    #[test]
    fn foreign_elements_are_not_document_elements_or_titles() {
        let mut d = Document::new();
        let math = d.create_element_in(Namespace::MathMl, "math", vec![]);
        d.append_child(d.root(), math).unwrap();
        assert_eq!(d.document_element(), None, "a foreign root element");
        assert_eq!(d.head(), None);
        assert_eq!(d.body(), None);
        let title = d.create_element_in(Namespace::Svg, "title", vec![]);
        d.append_child(math, title).unwrap();
        d.append_text(title, "foreign");
        assert_eq!(d.title(), None, "a foreign title is not the document title");
        let svg = d.create_element_in(Namespace::Svg, "svg", vec![]);
        d.append_child(math, svg).unwrap();
        let p = d.create_element_in(Namespace::Svg, "p", vec![]);
        d.append_child(svg, p).unwrap();
        assert_eq!(d.child_element(svg, "p"), None, "a foreign child");
        // An HTML document element wins over an earlier foreign one.
        let html = el(&mut d, "html");
        d.append_child(d.root(), html).unwrap();
        assert_eq!(d.document_element(), Some(html));
    }

    #[test]
    fn attribute_prefixes() {
        let e = ElementData::new_in(
            Namespace::Svg,
            "g",
            vec![
                Attribute::new_with_prefix("xlink", "href", "foo"),
                Attribute::new_with_prefix("xml", "lang", "en"),
                Attribute::new("viewBox", "0 0 1 1"),
            ],
        );
        assert_eq!(e.attr("xlink:href"), Some("foo"));
        assert_eq!(e.attr("xml:lang"), Some("en"));
        assert_eq!(e.attr("viewBox"), Some("0 0 1 1"));
        assert_eq!(e.attr("viewbox"), None, "foreign names are case-sensitive");
        assert_eq!(e.attr("XLINK:HREF"), None);
        assert_eq!(
            e.attrs
                .iter()
                .map(|a| a.qualified_name().into_owned())
                .collect::<Vec<_>>(),
            ["xlink:href", "xml:lang", "viewBox"]
        );
        // A repeated qualified name is dropped (the first one wins).
        let e = ElementData::new_in(
            Namespace::Svg,
            "g",
            vec![
                Attribute::new_with_prefix("xlink", "href", "first"),
                Attribute::new_with_prefix("xlink", "href", "second"),
                Attribute::new("viewBox", "a"),
                Attribute::new("viewbox", "b"),
            ],
        );
        assert_eq!(e.attrs.len(), 3, "case-sensitive duplicates are kept");
        assert_eq!(e.attr("xlink:href"), Some("first"));
        // `set_attr` splits a prefix, and a `viewbox` stays distinct.
        let mut e = e;
        e.set_attr("xml:lang", "de");
        assert_eq!(e.attr("xml:lang"), Some("de"));
        assert_eq!(e.attrs.len(), 4);
        e.set_attr("xlink:href", "replaced");
        assert_eq!(e.attr("xlink:href"), Some("replaced"));
        assert_eq!(e.attrs.len(), 4, "an existing name is replaced");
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
}
