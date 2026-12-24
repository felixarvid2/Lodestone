//! Which elements a change to one element can restyle: the subjects of the selectors that name
//! what changed.
//!
//! A selector such as `.open .item` says that a change of the class `open` matters to `.item`
//! elements below, not to everything below. [`Targets`] keeps that: a name of the subject of each
//! selector. The same goes for the place of an element among its siblings, which changes when
//! some come or go: [`Places`] keeps what the compounds with `:first-child` and its kind, and
//! those after a `+` or `~`, ask of their element.
//!
//! All of it errs on the side of too many elements.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

use lode_dom::{Document, ElementData, NodeId};

use crate::selector::{
    Combinator, Compound, Feature, Logical, Nth, Part, Pos, Pseudo, element_local_name,
    feature_hash,
};

/// For keys that are hashes already ([`feature_hash`]).
#[derive(Clone, Default)]
pub(crate) struct Hashed(u64);

impl Hasher for Hashed {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn write_u32(&mut self, h: u32) {
        // The table reads the top bits as well as the low ones.
        self.0 = u64::from(h).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

pub(crate) type HashMap32<T> = HashMap<u32, T, BuildHasherDefault<Hashed>>;
type HashSet32 = HashSet<u32, BuildHasherDefault<Hashed>>;

/// A name whatever its case is, as a key.
pub(crate) fn folded(name: &str) -> u32 {
    feature_hash(Feature::Attr, name)
}

/// Elements around a changed one, by a tag, id, class or attribute name they have, by how far
/// below they are, or by how far below one with such a name they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Targets {
    /// Hashes of which an element has one.
    names: HashSet32,
    /// Every element less than this many levels below the changed one is meant: 1 for its
    /// siblings, 2 for its children. 0: none.
    levels: u8,
    /// Every element at most this many levels below one with this name is meant: `.items` 1 for
    /// `.a .items > :first-child`.
    under: HashMap32<u8>,
}

const ALL_LEVELS: u8 = u8::MAX;

impl Targets {
    pub(crate) fn everything() -> Targets {
        Targets {
            levels: ALL_LEVELS,
            ..Targets::default()
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.levels == 0 && self.names.is_empty() && self.under.is_empty()
    }

    pub(crate) fn add(&mut self, other: &Targets) {
        self.levels = self.levels.max(other.levels);
        if self.levels == ALL_LEVELS {
            self.names.clear();
            self.under.clear();
        } else {
            self.names.extend(&other.names);
            for (&name, &levels) in &other.under {
                let most = self.under.entry(name).or_default();
                *most = levels.max(*most);
            }
        }
    }

    pub(crate) fn add_all<'t>(&mut self, others: impl IntoIterator<Item = &'t Targets>) {
        others.into_iter().for_each(|to| self.add(to));
    }

    /// Whether everything below is meant.
    pub(crate) fn is_everything(&self) -> bool {
        self.levels == ALL_LEVELS
    }

    /// The same elements seen from the parent.
    pub(crate) fn through_parent(mut self) -> Targets {
        if self.levels != 0 {
            self.levels = self.levels.saturating_add(1);
        }
        self
    }

    /// Without counting levels from the changed element, which is not where the selector says.
    pub(crate) fn at_any_level(mut self) -> Targets {
        if self.levels != 0 {
            self.levels = ALL_LEVELS;
        }
        self
    }

    /// Without counting any levels, for a flat tree that has others than the selectors see.
    pub(crate) fn in_flat_tree(self) -> Targets {
        let mut to = self.at_any_level();
        to.under.values_mut().for_each(|l| *l = ALL_LEVELS);
        to
    }

    /// The subject of a selector, any number of levels below what changes.
    fn subject(c: &Compound) -> Targets {
        let mut names = HashSet32::default();
        if add_names(c, &mut names) {
            Targets {
                names,
                ..Targets::default()
            }
        } else {
            Targets::everything()
        }
    }

    /// For each part of a selector, the subject as seen from the element the part matches.
    pub(crate) fn of(parts: &[Part]) -> Vec<Targets> {
        let Some(last) = parts.last() else {
            return Vec::new();
        };
        let named = Targets::subject(&last.compound);
        if named.levels == 0 {
            return vec![named; parts.len()];
        }
        let mut level = Some(0u8);
        let mut out = vec![named; parts.len()];
        // The nearest above the subject that has a name, and how far above it is.
        let mut under: Option<HashMap32<u8>> = None;
        for i in (0..parts.len()).rev() {
            out[i] = match (level, &under) {
                (Some(l), _) => Targets {
                    levels: l.saturating_add(1),
                    ..Targets::default()
                },
                (None, Some(under)) => Targets {
                    under: under.clone(),
                    ..Targets::default()
                },
                (None, None) => Targets::everything(),
            };
            let above = parts
                .get(i + 1)
                .is_some_and(|p| p.combinator == Combinator::Child);
            if let (Some(l), None, true) = (level, &under, above) {
                let mut names = HashSet32::default();
                if add_names(&parts[i].compound, &mut names) {
                    under = Some(names.into_iter().map(|n| (n, l)).collect());
                }
            }
            level = match parts[i].combinator {
                Combinator::Child => level.map(|l| l.saturating_add(1)),
                Combinator::NextSibling | Combinator::SubsequentSibling => level,
                _ => None,
            };
        }
        out
    }

    /// Whether an element with these names, `level` levels below what changed (1: a child), is
    /// meant.
    fn hit(&self, level: u8, names: &[u32]) -> bool {
        level < self.levels
            || (!self.names.is_empty() && names.iter().any(|n| self.names.contains(n)))
    }

    /// Whether an element more than `level` levels below can be meant.
    fn reaches_below(&self, level: u8) -> bool {
        !self.names.is_empty() || !self.under.is_empty() || level.saturating_add(1) < self.levels
    }

    /// Whether looking for these below an element finds all that `other` means below one in it.
    fn covers(&self, other: &Targets) -> bool {
        let under = |(n, levels): (&u32, &u8)| self.under.get(n).is_some_and(|l| l >= levels);
        other.levels == 0 && other.names.is_subset(&self.names) && other.under.iter().all(under)
    }

    /// How many levels below an element with these names are meant for them.
    fn levels_under(&self, names: &[u32]) -> u8 {
        if self.under.is_empty() {
            return 0;
        }
        let under = names.iter().filter_map(|n| self.under.get(n));
        under.copied().max().unwrap_or(0)
    }
}

/// Adds a name that every element matching `c` has one of. `false`: there is none.
fn add_names(c: &Compound, names: &mut HashSet32) -> bool {
    // A host has no names in the tree that says `:host`.
    if c.pseudos
        .iter()
        .any(|p| matches!(p, Pseudo::Host(_) | Pseudo::HostContext(_)))
    {
        return false;
    }
    let own = c
        .ids
        .first()
        .map(|i| feature_hash(Feature::Id, i))
        .or_else(|| c.classes.first().map(|c| feature_hash(Feature::Class, c)))
        .or_else(|| {
            let a = c.attrs.first()?;
            Some(feature_hash(Feature::Attr, &a.name))
        })
        .or_else(|| c.tag.as_ref().map(|t| feature_hash(Feature::Tag, t)));
    if let Some(own) = own {
        names.insert(own);
        return true;
    }
    c.pseudos.iter().any(|p| match p {
        Pseudo::Logical(Logical::Is | Logical::Where, args) => {
            let mut some = HashSet32::default();
            let all = args.iter().all(|a| {
                a.last()
                    .is_some_and(|last| add_names(&last.compound, &mut some))
            });
            if all {
                names.extend(some);
            }
            all
        }
        _ => false,
    })
}

fn names_of(data: &ElementData, names: &mut Vec<u32>) {
    names.clear();
    names.push(feature_hash(Feature::Tag, element_local_name(data)));
    names.extend(data.id().map(|id| feature_hash(Feature::Id, id)));
    names.extend(data.classes().map(|c| feature_hash(Feature::Class, c)));
    names.extend(
        data.attrs
            .iter()
            .map(|a| feature_hash(Feature::Attr, &a.name)),
    );
}

/// The first of the children, and the first of its type.
const FIRST: u8 = 1;
const FIRST_OF_TYPE: u8 = 2;
const LAST: u8 = 4;
const LAST_OF_TYPE: u8 = 8;
/// What is counted from the start: only what is after a change.
const FROM_START: u8 = 16;
/// What is counted from the end: only what is before a change.
const FROM_END: u8 = 32;
/// Anything about the siblings.
const ANY: u8 = 64;

fn kinds(nth: &Nth) -> u8 {
    match (nth.a == 0 && nth.b == 1, nth.from_end, nth.of_type) {
        (true, false, false) => FIRST,
        (true, false, true) => FIRST_OF_TYPE,
        (true, true, false) => LAST,
        (true, true, true) => LAST_OF_TYPE,
        (false, false, _) => FROM_START,
        (false, true, _) => FROM_END,
    }
}

/// What a selector asks of the parent of an element (`child`), or of something above it: one of
/// these names.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Above {
    child: bool,
    names: Vec<u32>,
}

impl Above {
    /// What the selector `parts` asks above the element its part `i` matches.
    fn of(parts: &[Part], i: usize) -> Option<Above> {
        // What is beside it has the same parent.
        let beside = |c| matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling);
        let first = (0..=i).rev().find(|&i| !beside(parts[i].combinator))?;
        let child = match parts[first].combinator {
            Combinator::Child => true,
            Combinator::Descendant => false,
            _ => return None,
        };
        let mut names = HashSet32::default();
        if !add_names(&parts[first.checked_sub(1)?].compound, &mut names) {
            return None;
        }
        let mut names: Vec<u32> = names.into_iter().collect();
        names.sort_unstable();
        Some(Above { child, names })
    }
}

/// The names of the parent of some elements, and of all that is above them.
struct Parents<'d> {
    doc: &'d Document,
    parent: NodeId,
    names: Vec<u32>,
    above: std::cell::OnceCell<HashSet32>,
}

impl<'d> Parents<'d> {
    fn new(doc: &'d Document, parent: NodeId) -> Self {
        let mut names = Vec::new();
        if let Some(data) = doc.element(parent) {
            names_of(data, &mut names);
        }
        Parents {
            doc,
            parent,
            names,
            above: Default::default(),
        }
    }

    fn have(&self, asked: Option<&Above>) -> bool {
        let Some(asked) = asked else {
            return true;
        };
        if asked.child {
            return asked.names.iter().any(|n| self.names.contains(n));
        }
        let above = self.above.get_or_init(|| {
            let mut all = HashSet32::default();
            let mut names = Vec::new();
            let mut cur = Some(self.parent);
            while let Some(n) = cur {
                if let Some(data) = self.doc.element(n) {
                    names_of(data, &mut names);
                    all.extend(&names);
                }
                cur = self.doc.node(n).parent();
            }
            all
        });
        asked.names.iter().any(|n| above.contains(n))
    }
}

/// What a place of the kinds `asks` among its siblings can change for an element with `above` it:
/// its own style, and that of others.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    asks: u8,
    above: Option<Above>,
    own: bool,
    to: Targets,
}

/// Most places told apart for one name. The rest count as one.
const MAX_PLACES: usize = 128;

fn put(places: &mut Vec<Place>, asks: u8, above: Option<&Above>, to: Option<&Targets>) {
    let same = |p: &Place| p.asks == asks && p.above.as_ref() == above;
    let i = match places.iter().position(same) {
        Some(i) => i,
        None if places.len() < MAX_PLACES => {
            places.push(Place {
                asks,
                above: above.cloned(),
                own: false,
                to: Targets::default(),
            });
            places.len() - 1
        }
        None => MAX_PLACES - 1,
    };
    let place = &mut places[i];
    if !same(place) {
        place.asks |= asks;
        place.above = None;
    }
    match to {
        None => place.own = true,
        Some(to) => place.to.add(to),
    }
}

/// What depends on the place of an element among its siblings, by a name of the element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Places {
    named: HashMap32<Vec<Place>>,
    unnamed: Vec<Place>,
    /// The kinds of places anything asks for.
    asked: u8,
    /// A compound to the left of a sibling combinator asks for its place from the end: what is
    /// before a change can matter to what is after it, wherever that is.
    from_end_beside: bool,
}

impl Places {
    /// `c` asks for a place of the kinds `asks`. It matches the subject of its selector (`to`:
    /// `None`), or something that `to` is below or beside.
    fn add(&mut self, c: &Compound, asks: u8, above: Option<&Above>, to: Option<&Targets>) {
        self.asked |= asks;
        let mut names = HashSet32::default();
        if add_names(c, &mut names) {
            for n in names {
                put(self.named.entry(n).or_default(), asks, above, to);
            }
        } else {
            put(&mut self.unnamed, asks, above, to);
        }
    }

    /// Records what the part `i` of a selector asks for with its pseudo-classes and as what
    /// follows a `+` or `~` (`follows`), at `pos` in the whole.
    pub(crate) fn scan(&mut self, parts: &[Part], i: usize, follows: bool, pos: Pos, to: &Targets) {
        let c = &parts[i].compound;
        let mut asks = if follows { FROM_START } else { 0 };
        for p in &c.pseudos {
            asks |= match p {
                Pseudo::Nth(nth) => kinds(nth),
                Pseudo::Only { of_type: false } => FIRST | LAST,
                Pseudo::Only { of_type: true } => FIRST_OF_TYPE | LAST_OF_TYPE,
                Pseudo::NthOf { .. } => ANY,
                _ => 0,
            };
        }
        if asks == 0 {
            return;
        }
        let above = Above::of(parts, i);
        let above = above.as_ref();
        match pos {
            Pos::Own => self.add(c, asks, above, None),
            Pos::Anc => self.add(c, asks, above, Some(to)),
            // What it is beside follows it, or counts it, and is recorded for that.
            Pos::Sib | Pos::Both => {
                self.from_end_beside |= asks & (LAST | LAST_OF_TYPE | FROM_END | ANY) != 0;
                if pos == Pos::Both {
                    self.add(c, asks, above, Some(to));
                }
            }
        }
    }

    /// Calls `own` for the children of `parent` whose own style can have changed when `added`
    /// came and others went (`gaps`, see [`crate::DirtyRoot::gaps`]), and `others` with what is to
    /// be looked for below and beside a child. Not for the added ones.
    pub(crate) fn changed(
        &self,
        doc: &Document,
        parent: NodeId,
        added: &lode_dom::NodeSet,
        gaps: &[Option<NodeId>],
        mut own: impl FnMut(NodeId),
        mut others: impl FnMut(NodeId, &Targets),
    ) {
        if self.asked == 0 {
            return;
        }
        let kids: Vec<(NodeId, &ElementData)> = doc
            .children(parent)
            .filter_map(|c| Some((c, doc.element(c)?)))
            .collect();
        let is_new = |i: usize| added.contains(&kids[i].0);
        let new = || (0..kids.len()).filter(|&i| is_new(i));
        // Every old child after something that went is from here on, and every one before it is
        // below the end: what followed it then is still there, or came, or went and has a gap of
        // its own (it can be both: moved).
        let mut gone: Option<(usize, usize)> = None;
        if !gaps.is_empty() {
            let mut follows: lode_dom::NodeSet = gaps.iter().copied().flatten().collect();
            let mut see = |i: usize| {
                let (from, end) = gone.unwrap_or((i, i));
                gone = Some((from.min(i), end.max(i)));
            };
            for (i, (kid, _)) in kids.iter().enumerate() {
                if follows.is_empty() {
                    break;
                }
                if follows.remove(kid) {
                    see(i);
                }
            }
            if gaps.contains(&None) {
                see(kids.len());
            }
            gone = gone.or(Some((0, kids.len())));
        }
        let came = new().next().zip(new().next_back());
        let (from, end) = match (gone, came) {
            (Some((from, end)), Some((first, last))) => (from.min(first), end.max(last)),
            (Some(gone), None) => gone,
            (None, Some(came)) => came,
            // Only text came or went.
            (None, None) => return,
        };
        let mut places = vec![ANY; kids.len()];
        for (i, place) in places.iter_mut().enumerate() {
            if i >= from || self.from_end_beside {
                *place |= FROM_START;
            }
            if i < end {
                *place |= FROM_END;
            }
        }
        // Another one than before is the first if a new one is, and then the first that is not
        // new was the first; or if one before it went. So for each type, and at the end.
        let mut ends = |order: &mut dyn Iterator<Item = usize>, one: u8, of_type: u8| {
            let went = |i: usize| match (gone, one) {
                (Some((from, _)), FIRST) => from <= i,
                (Some((_, end)), _) => i < end,
                (None, _) => false,
            };
            // What was seen: anything, and one that is not new.
            let mut any = [false; 2];
            let mut types: HashMap<&str, [bool; 2]> = HashMap::new();
            let see = |seen: &mut [bool; 2], i: usize, old: bool| {
                let moved = old && !seen[1] && (seen[0] || went(i));
                *seen = [true, seen[1] || old];
                moved
            };
            for i in order {
                let old = !is_new(i);
                if see(&mut any, i, old) {
                    places[i] |= one;
                }
                if self.asked & of_type != 0 {
                    let name = kids[i].1.name.as_str();
                    if see(types.entry(name).or_default(), i, old) {
                        places[i] |= of_type;
                    }
                } else if any[1] {
                    break;
                }
            }
        };
        ends(&mut (0..kids.len()), FIRST, FIRST_OF_TYPE);
        ends(&mut (0..kids.len()).rev(), LAST, LAST_OF_TYPE);
        let parents = Parents::new(doc, parent);
        let unnamed = self.unnamed.iter();
        let unnamed: Vec<&Place> = unnamed.filter(|p| parents.have(p.above.as_ref())).collect();
        let mut names = Vec::new();
        for (i, &(node, data)) in kids.iter().enumerate() {
            let place = places[i];
            if is_new(i) || self.asked & place == 0 {
                continue;
            }
            let mut look = |p: &Place| {
                if p.own {
                    own(node);
                }
                if !p.to.is_empty() {
                    others(node, &p.to);
                }
            };
            let asks = |p: &&Place| p.asks & place != 0;
            unnamed.iter().copied().filter(asks).for_each(&mut look);
            if !self.named.is_empty() {
                names_of(data, &mut names);
                let named = names.iter().filter_map(|n| self.named.get(n)).flatten();
                named
                    .filter(asks)
                    .filter(|p| parents.have(p.above.as_ref()))
                    .for_each(look);
            }
        }
    }
}

/// Most sets of targets looked for at once, before everything below counts as meant.
const MAX_ACTIVE: usize = 24;

/// The elements that the targets of `starts` mean, each looked for below its key in the flat
/// tree, and those with too many things to look for below them, which stand for everything there.
/// `skip`: everything below the element is restyled anyway.
pub(crate) fn find(
    doc: &Document,
    starts: &lode_dom::NodeMap<Targets>,
    skip: impl Fn(NodeId) -> bool,
) -> (Vec<NodeId>, Vec<NodeId>) {
    let (mut found, mut everything) = (Vec::new(), Vec::new());
    let mut above: lode_dom::NodeSet = lode_dom::NodeSet::default();
    for &start in starts.keys() {
        for a in doc.flat_ancestors(start) {
            if !above.insert(a) {
                break;
            }
        }
    }
    let mut names = Vec::new();
    // What is looked for, and the depth of the walk where it was asked for.
    let mut active: Vec<(&Targets, usize)> = Vec::new();
    for (&start, targets) in starts {
        // One below another is come to from there.
        if skip(start) || doc.flat_ancestors(start).any(|a| starts.contains_key(&a)) {
            continue;
        }
        active.clear();
        active.push((targets, 0));
        // The children to visit, how much was looked for above them, and how many levels are
        // meant from there on, whatever is in them.
        let mut stack = vec![(doc.flat_children(start), 0, 0u8)];
        loop {
            let depth = stack.len();
            let Some((kids, before, meant)) = stack.last_mut() else {
                break;
            };
            let Some(n) = kids.next() else {
                active.truncate(*before);
                stack.pop();
                continue;
            };
            let meant = *meant;
            let mut meant_below = match meant {
                ALL_LEVELS => ALL_LEVELS,
                n => n.saturating_sub(1),
            };
            let level = |from: usize| u8::try_from(depth - from).unwrap_or(ALL_LEVELS - 1);
            if let Some(data) = doc.element(n) {
                if skip(n) {
                    continue;
                }
                names_of(data, &mut names);
                if meant > 0 || active.iter().any(|&(t, from)| t.hit(level(from), &names)) {
                    found.push(n);
                }
                for (t, _) in &active {
                    meant_below = meant_below.max(t.levels_under(&names));
                }
            }
            let more = starts.get(&n);
            let below = meant_below > 0
                || more.is_some()
                || above.contains(&n)
                || active.iter().any(|&(t, from)| t.reaches_below(level(from)));
            if !below {
                continue;
            }
            // Anchors of `:has()` in each other ask for the same.
            let more = more.filter(|m| !active.iter().any(|(t, _)| t.covers(m)));
            if active.len() == MAX_ACTIVE && more.is_some() {
                everything.push(n);
                continue;
            }
            let before = active.len();
            active.extend(more.map(|t| (t, depth)));
            stack.push((doc.flat_children(n), before, meant_below));
        }
    }
    (found, everything)
}
