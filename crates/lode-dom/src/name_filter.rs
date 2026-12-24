//! A summary of the names an element has, kept with its node, so that a search turns down most
//! elements without reading their attributes: they are strings of their own, all over memory.

use super::{Document, ElementData, NodeData, NodeId};

/// The type, class and attribute names of an element, or names that are asked for. Several
/// names can have the same bits: an element may be told to have a name that it does not have,
/// never the other way round. ASCII case does not count.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct NameFilter(u64);

const TYPE: u64 = 1;
const CLASS: u64 = 2;
const ATTRIBUTE: u64 = 3;

fn bits(kind: u64, name: &str) -> u64 {
    // The names are the page's own: one that makes them collide makes its searches slower.
    let hash = name.bytes().fold(kind, |h, b| {
        (h.rotate_left(5) ^ u64::from(b | 0x20)).wrapping_mul(0x517c_c1b7_2722_0a95)
    });
    1 << (hash >> 58) | 1 << (hash >> 52 & 63)
}

impl NameFilter {
    /// Adds the local name of an element.
    pub fn add_type(&mut self, name: &str) {
        self.0 |= bits(TYPE, name);
    }

    pub fn add_class(&mut self, name: &str) {
        self.0 |= bits(CLASS, name);
    }

    /// Adds the local name of an attribute.
    pub fn add_attribute(&mut self, name: &str) {
        self.0 |= bits(ATTRIBUTE, name);
    }

    /// Whether an element with these names can have all of `asked`.
    pub fn may_have(self, asked: NameFilter) -> bool {
        self.0 & asked.0 == asked.0
    }

    pub(super) fn of(data: &NodeData) -> NameFilter {
        let mut names = NameFilter::default();
        let NodeData::Element(ElementData { name, attrs, .. }) = data else {
            return names;
        };
        names.add_type(name);
        if let Some((_, local)) = name.rsplit_once(':') {
            names.add_type(local);
        }
        for a in attrs {
            names.add_attribute(&a.name);
            if a.name.eq_ignore_ascii_case("class") {
                for class in a.value.split_ascii_whitespace() {
                    names.add_class(class);
                }
            }
        }
        names
    }
}

impl Document {
    /// The names of `node`; none when it is not an element.
    pub fn names_of(&self, node: NodeId) -> NameFilter {
        self.get(node).map_or_else(NameFilter::default, |n| {
            debug_assert_eq!(n.names, NameFilter::of(&n.data), "{:?}", n.data);
            n.names
        })
    }

    /// Takes in that an attribute of `node` changed.
    pub(super) fn names_changed(&mut self, node: NodeId) {
        if let Some(n) = self.get_mut(node) {
            n.names = NameFilter::of(&n.data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Attribute;

    #[test]
    fn the_names_follow_the_element() {
        let mut d = Document::new();
        let asked = |f: fn(&mut NameFilter)| {
            let mut asked = NameFilter::default();
            f(&mut asked);
            asked
        };
        let (div, big) = (asked(|n| n.add_type("DIV")), asked(|n| n.add_class("Big")));
        let data = asked(|n| n.add_attribute("data-x"));
        let n = d.create_element("div", vec![Attribute::new("class", "a big")]);
        assert!(d.names_of(n).may_have(div) && d.names_of(n).may_have(big));
        assert!(!d.names_of(n).may_have(data));
        d.set_attribute(n, "DATA-x", "1");
        assert!(d.names_of(n).may_have(data));
        d.set_attribute(n, "class", "a");
        assert!(!d.names_of(n).may_have(big));
        d.remove_attribute(n, "data-x");
        assert!(!d.names_of(n).may_have(data));
        d.merge_attrs_if_absent(n, [("data-X".to_string(), String::new())], 9);
        assert!(d.names_of(n).may_have(data));
        let mut other = Document::new();
        let taken = other.take_node(&mut d, n).unwrap();
        assert!(other.names_of(taken).may_have(data));
        let text = d.create_text("div");
        assert!(!d.names_of(text).may_have(div));
        // Every element has what nobody asks for.
        assert!(d.names_of(text).may_have(NameFilter::default()));
    }
}
