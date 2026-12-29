//! CSS counters and quotes (CSS Lists 3 §4, CSS Content 3 §2.4), evaluated while boxes are
//! generated.
//!
//! Counters depend on the document order of the elements that generate boxes (an element with
//! `display: none` neither resets nor increments, and neither does its subtree or its
//! pseudo-elements), so they are computed here, in the one tree-order walk of box generation,
//! and not in the cascade (which also visits `display: none` subtrees and has no per-box
//! state).
//!
//! Scoping: a counter created by an element (`counter-reset`, or instantiated by an increment
//! or a `counter()` use) lives in the *frame* of its parent, the list of that parent's children
//! with its pseudo-elements: it is visible to the element, its following siblings and all their
//! descendants, and goes away when the parent's frame ends. A counter of the same name created
//! in the same frame (by the element itself or a preceding sibling) is replaced; one from an
//! outer frame is nested (`counters()` lists them outermost first).
//!
//! An element's properties apply in the order `counter-reset`, `counter-increment`,
//! `counter-set`. `display: list-item` adds an implicit `counter-increment: list-item` (by the
//! counter's step: -1 for `ol reversed`) unless the element names `list-item` itself, and
//! `li value` an implicit `counter-set`. `ol` / `ul` / `menu` implicitly reset `list-item`
//! (to `start - 1`, or for `reversed` to `start + 1`) unless they name it themselves.
//!
//! Caps (see `docs/SECURITY_MODEL.md`): at most [`MAX_LIVE_COUNTERS`] counters in scope at once
//! (further instantiations are ignored), at most one counter per name and frame (so
//! `counters()` joins at most [`crate::box_gen::MAX_DEPTH`] values), a generated string of at
//! most [`MAX_CONTENT_BYTES`] bytes, and [`MAX_DYNAMIC_BYTES`] of computed text (counter,
//! `counters()`, `attr()` and quote output) for the whole document: past it these items
//! generate nothing. Counter values saturate at the `i32` limits.

use std::collections::HashMap;
use std::sync::Arc;

use lode_css::{ContentItem, CounterOp, CounterStyles, MAX_CONTENT_BYTES, Quotes};

/// Most counters in scope at the same time, over the whole document.
pub(crate) const MAX_LIVE_COUNTERS: usize = 1 << 16;
/// Most bytes of computed generated text (not counting literal strings) in one document.
pub(crate) const MAX_DYNAMIC_BYTES: usize = 4 << 20;
/// Most events kept in the lookahead log that calculates the starting value of a
/// `counter-reset: reversed(<name>)` entry without one (CSS Lists 3 §4.4.2).
pub(crate) const MAX_REVERSED_LOG_EVENTS: usize = 1 << 18;
/// Most counter operations kept in that log.
pub(crate) const MAX_REVERSED_LOG_OPS: usize = 1 << 20;

/// How the starting value of a reversed counter without an initial value is obtained.
#[derive(Clone, Debug, Default)]
enum ReversedMode {
    /// Not calculating (the document has no such reset, or a unit test calls the engine
    /// directly): such a reset starts at 0.
    #[default]
    Off,
    /// Record the counter operations of the box generation pass, then calculate all starting
    /// values from the log (see [`solve_reversed_log`]).
    Record(Box<ReversedLog>),
    /// Use the starting values calculated from the recorded pass, in encounter order.
    Replay { values: Vec<i32>, next: usize },
}

/// The lookahead log of one box generation pass.
#[derive(Clone, Default, Debug)]
struct ReversedLog {
    /// How many frames were open when recording started; a frame entered before it has no
    /// `FrameEnter` event, so the replay starts with that many frames.
    start_depth: Option<usize>,
    events: Vec<LogEvent>,
    ops: usize,
    dynamic_count: usize,
    started: bool,
    overflow: bool,
}

#[derive(Clone, Debug)]
enum LogEvent {
    FrameEnter,
    FrameExit,
    Apply(Box<ApplyLog>),
}

/// One `apply` call with something that can change counters.
#[derive(Clone, Debug)]
struct ApplyLog {
    /// The innermost style containment scope's frame threshold, if any.
    scope: Option<usize>,
    /// The implicit `list-item` reset of `ol` / `ul` / `menu` was applied.
    implicit_reset: bool,
    resets: Vec<LogReset>,
    increments: Vec<LogOp>,
    sets: Vec<LogOp>,
    /// The implicit `list-item` increment of `display: list-item` was applied.
    implicit_increment: bool,
    /// `li value`: the implicit `list-item` `counter-set`, when applied.
    implicit_value: Option<i32>,
}

#[derive(Clone, Debug)]
struct LogReset {
    name: Arc<str>,
    /// The id of a reversed reset without an initial value.
    dynamic: Option<usize>,
}

#[derive(Clone, Debug)]
struct LogOp {
    name: Arc<str>,
    value: i32,
}

#[derive(Clone, Debug)]
struct Counter {
    value: i32,
    /// The implicit increment of a `list-item` counter (-1 for `ol reversed`).
    step: i32,
    /// The frame that created the counter.
    frame: usize,
}

/// One open style containment boundary (CSS Containment 2 §3.4): counters created in the
/// element's subtree (its child frame `frame` and deeper) are the ones its scoped
/// `counter-increment` and `counter-set` may change; the quote depth before it is restored
/// after the subtree.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct StyleScope {
    frame: usize,
    quote_depth: usize,
}

/// What an element does to the counters, besides its own properties.
#[derive(Default)]
pub(crate) struct ListInfo {
    /// `ol` / `ul` / `menu`: the value and step of the implicit `list-item` reset (used when
    /// the element does not name `list-item` in `counter-reset`).
    pub reset: Option<(i32, i32)>,
    /// `display: list-item`: increments `list-item` (unless named in `counter-increment`).
    pub item: bool,
    /// `li value`: the implicit `counter-set: list-item`.
    pub value: Option<i32>,
}

/// The counter and quote state of one box generation pass.
#[derive(Clone, Debug, Default)]
pub(crate) struct Counters {
    by_name: HashMap<Arc<str>, Vec<Counter>>,
    /// The names of the counters created, in creation order; each frame owns a suffix.
    created: Vec<Arc<str>>,
    /// `created.len()` at the start of each open frame (the document frame is implicit).
    frames: Vec<usize>,
    quote_depth: usize,
    /// The open style containment boundaries, innermost last.
    style_scopes: Vec<StyleScope>,
    dynamic_bytes: usize,
    /// The counter styles `counter()` and `counters()` format with.
    styles: Arc<CounterStyles>,
    /// The name `list-item`, allocated once (see [`Counters::list_item`]).
    list_item: Option<Arc<str>>,
    /// The boxes being generated, innermost last (see [`Counters::watch`]).
    watches: Vec<Watch>,
    /// How reversed counters without an initial value are calculated.
    reversed_mode: ReversedMode,
}

/// Most counters from outside that a box can use and still be kept (see [`Notes`]).
const MAX_SEEN: usize = 8;

/// What the generation of a box has used so far of the state it found.
#[derive(Clone, Debug, Default)]
struct Watch {
    /// The number of open frames when it began: a counter of a later one is its own.
    frames: usize,
    notes: Notes,
    /// It used something that [`Notes`] cannot tell.
    tainted: bool,
}

/// What the content of a box used of the counters, quotes and generated text before it, and what
/// it left: generating it again gives the same wherever it finds the same.
#[derive(Clone, Debug, Default)]
pub(crate) struct Notes {
    counters: Vec<Seen>,
    /// The quote depth before and after.
    quotes: Option<(usize, usize)>,
    /// The bytes of computed text (see [`MAX_DYNAMIC_BYTES`]).
    bytes: usize,
}

/// A counter of an element around a box or before it.
#[derive(Clone, Debug)]
struct Seen {
    name: Arc<str>,
    /// Its value and step before; `None` when there was none of the name.
    before: Option<(i32, i32)>,
    after: i32,
    /// The values of those of the name around that one, when they were used too.
    around: Option<Box<[i32]>>,
}

impl Notes {
    fn is_empty(&self) -> bool {
        self.counters.is_empty() && self.quotes.is_none() && self.bytes == 0
    }
}

const LIST_ITEM: &str = "list-item";

impl Counters {
    /// Whether `self` and `other` are the same state: the same counters with the same values,
    /// steps and frames, the same frames and quote depth (used by debug builds to check that
    /// generating a reused box again changes nothing, see `crate::box_reuse`).
    #[cfg(debug_assertions)]
    pub fn same_state(&self, other: &Self) -> bool {
        let same = |a: &[Counter], b: &[Counter]| {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(x, y)| x.value == y.value && x.step == y.step && x.frame == y.frame)
        };
        self.by_name.len() == other.by_name.len()
            && self
                .by_name
                .iter()
                .all(|(k, v)| other.by_name.get(k).is_some_and(|w| same(v, w)))
            && self.created == other.created
            && self.frames == other.frames
            && self.quote_depth == other.quote_depth
            && self.style_scopes == other.style_scopes
            && self.dynamic_bytes == other.dynamic_bytes
    }

    #[cfg(test)]
    pub fn new() -> Self {
        Counters::default()
    }

    /// A fresh state formatting with `styles` (the document's `@counter-style` rules).
    pub fn with_styles(styles: Arc<CounterStyles>) -> Self {
        Counters {
            styles,
            ..Counters::default()
        }
    }

    /// A fresh state that records reversed-counter lookahead events.
    pub fn recording_with_styles(styles: Arc<CounterStyles>) -> Self {
        Counters {
            reversed_mode: ReversedMode::Record(Box::default()),
            ..Counters::with_styles(styles)
        }
    }

    /// A fresh state that uses `values` for reversed counters without an initial value.
    pub fn replaying_with_styles(styles: Arc<CounterStyles>, values: Vec<i32>) -> Self {
        Counters {
            reversed_mode: ReversedMode::Replay { values, next: 0 },
            ..Counters::with_styles(styles)
        }
    }

    /// The starting values of the reversed counters without an initial value encountered
    /// while recording, in encounter order. Empty when none was encountered; `None` when not
    /// recording.
    pub fn recorded_reversed_values(&self) -> Option<Vec<i32>> {
        let ReversedMode::Record(log) = &self.reversed_mode else {
            return None;
        };
        if log.dynamic_count == 0 {
            return Some(Vec::new());
        }
        Some(solve_reversed_log(log))
    }

    /// Begins to note what a box uses of the state before it.
    pub fn watch(&mut self) {
        self.watches.push(Watch {
            frames: self.frames.len(),
            notes: Notes {
                bytes: self.dynamic_bytes,
                ..Notes::default()
            },
            tainted: false,
        });
    }

    /// The box whose generation began last uses something besides its own part of the document.
    pub fn taint(&mut self) {
        if let Some(w) = self.watches.last_mut() {
            w.tainted = true;
        }
    }

    /// The box whose generation began last is done: `Err` when it was made of more than its own
    /// part of the document and what [`Notes`] tell, which are `None` when there are none.
    pub fn unwatch(&mut self) -> Result<Option<Notes>, ()> {
        let Some(Watch {
            mut notes, tainted, ..
        }) = self.watches.pop()
        else {
            return Err(());
        };
        if tainted || self.dynamic_room() < MAX_CONTENT_BYTES {
            self.taint();
            return Err(());
        }
        notes.bytes = self.dynamic_bytes - notes.bytes;
        if notes.is_empty() {
            return Ok(None);
        }
        for c in &mut notes.counters {
            let now = self.by_name.get(&c.name).and_then(|s| s.last());
            c.after = now.map_or(0, |c| c.value);
        }
        if let Some((_, after)) = &mut notes.quotes {
            *after = self.quote_depth;
        }
        // The box around it used them too, those that are not its own.
        for c in &notes.counters {
            self.note(&c.name, c.before);
            if c.around.is_some() {
                self.note_use_of_all(&c.name);
            }
        }
        if let Some((before, _)) = notes.quotes {
            self.note_quotes(before);
        }
        Ok(Some(notes))
    }

    /// Does what generating the box with these `notes` again would do, when it would give the same
    /// box here.
    pub fn replay(&mut self, notes: &Notes) -> bool {
        let same = |c: &Seen| {
            let now = self.by_name.get(&c.name).and_then(|s| s.split_last());
            now.map(|(c, _)| (c.value, c.step)) == c.before
                && (c.around.as_ref()).is_none_or(|a| {
                    let around = now.map_or(&[][..], |(_, a)| a);
                    around.iter().map(|c| c.value).eq(a.iter().copied())
                })
        };
        // See [`Counters::note`].
        let scope = self.style_scopes.last().map(|s| s.frame);
        if !notes.counters.iter().all(same)
            || !notes.counters.is_empty() && scope.is_some_and(|s| s <= self.frames.len())
            || notes.quotes.is_some_and(|(q, _)| q != self.quote_depth)
            || self.dynamic_room() < notes.bytes + MAX_CONTENT_BYTES
        {
            return false;
        }
        for c in &notes.counters {
            self.note(&c.name, c.before);
            if c.around.is_some() {
                self.note_use_of_all(&c.name);
            }
            let now = self.by_name.get_mut(&c.name).and_then(|s| s.last_mut());
            if let Some(now) = now {
                now.value = c.after;
            }
        }
        if let Some((before, after)) = notes.quotes {
            self.note_quotes(before);
            self.quote_depth = after;
        }
        self.dynamic_bytes += notes.bytes;
        true
    }

    /// Notes that the innermost counter of `name`, now with the value and step `now`, is used.
    fn note(&mut self, name: &Arc<str>, now: Option<(i32, i32)>) {
        let Some(w) = self.watches.last() else {
            return;
        };
        let own = self.by_name.get(name).and_then(|s| s.last());
        if own.is_none_or(|c| c.frame <= w.frames) {
            self.note_outside(name, now);
        }
    }

    /// Notes that the innermost counter of `name` from outside the box, now with the value and
    /// step `now`, is used.
    fn note_outside(&mut self, name: &Arc<str>, now: Option<(i32, i32)>) {
        let Some(w) = self.watches.last_mut() else {
            return;
        };
        if w.notes.counters.iter().any(|c| c.name == *name) {
            return;
        }
        // Whether a counter counts depends on where the scope around the box begins.
        let scoped = self.style_scopes.last();
        if scoped.is_some_and(|s| s.frame <= w.frames) || w.notes.counters.len() == MAX_SEEN {
            w.tainted = true;
            return;
        }
        w.notes.counters.push(Seen {
            name: name.clone(),
            before: now,
            after: 0,
            around: None,
        });
    }

    /// [`Counters::note`] before a use of `name`.
    fn note_use(&mut self, name: &Arc<str>) {
        if !self.watches.is_empty() {
            let now = self.by_name.get(name).and_then(|s| s.last());
            self.note(name, now.map(|c| (c.value, c.step)));
        }
    }

    /// Notes that all counters of `name` are used.
    fn note_use_of_all(&mut self, name: &Arc<str>) {
        let Some(frames) = self.watches.last().map(|w| w.frames) else {
            return;
        };
        let stack = self.by_name.get(name).map_or(&[][..], |s| s);
        let outside = &stack[..stack.partition_point(|c| c.frame <= frames)];
        let now = outside.last().map(|c| (c.value, c.step));
        let around = outside.split_last().map_or(&[][..], |(_, a)| a);
        let around: Box<[i32]> = around.iter().map(|c| c.value).collect();
        self.note_outside(name, now);
        if let Some(w) = self.watches.last_mut()
            && let Some(c) = w.notes.counters.iter_mut().find(|c| c.name == *name)
        {
            c.around = Some(around);
        }
    }

    /// Notes that the quote depth, now `now`, is used.
    fn note_quotes(&mut self, now: usize) {
        if let Some(w) = self.watches.last_mut() {
            w.notes.quotes.get_or_insert((now, now));
        }
    }

    /// Opens the frame of an element's children (and its pseudo-elements).
    pub fn enter_frame(&mut self) {
        self.log_frame(true);
        self.frames.push(self.created.len());
    }

    /// Appends a frame event to the lookahead log while recording.
    fn log_frame(&mut self, enter: bool) {
        if let ReversedMode::Record(log) = &mut self.reversed_mode
            && log.started
            && !log.overflow
        {
            if log.events.len() >= MAX_REVERSED_LOG_EVENTS {
                log.overflow = true;
            } else {
                log.events.push(if enter {
                    LogEvent::FrameEnter
                } else {
                    LogEvent::FrameExit
                });
            }
        }
    }

    /// Opens the style containment scope of an element (CSS Containment 2 §3.4): its
    /// subtree's counters are created in the frame `enter_frame` is about to open (and deeper
    /// frames), and its quote depth changes are undone at the end.
    pub fn enter_style_scope(&mut self) {
        self.style_scopes.push(StyleScope {
            frame: self.frames.len() + 1,
            quote_depth: self.quote_depth,
        });
    }

    /// Closes the innermost style containment scope and restores its quote depth.
    pub fn exit_style_scope(&mut self) {
        if let Some(scope) = self.style_scopes.pop() {
            self.quote_depth = scope.quote_depth;
        }
    }

    /// Closes the innermost frame: its counters go out of scope.
    pub fn exit_frame(&mut self) {
        self.log_frame(false);
        let Some(mark) = self.frames.pop() else {
            return;
        };
        while self.created.len() > mark {
            let Some(name) = self.created.pop() else {
                break;
            };
            if let Some(stack) = self.by_name.get_mut(&name) {
                stack.pop();
                if stack.is_empty() {
                    self.by_name.remove(&name);
                }
            }
        }
    }

    /// Creates a counter in the current frame, or resets the one this frame already created.
    fn instantiate(&mut self, name: &Arc<str>, value: i32, step: i32) {
        let frame = self.frames.len();
        if let Some(top) = self.by_name.get_mut(name).and_then(|s| s.last_mut())
            && top.frame == frame
        {
            top.value = value;
            top.step = step;
            return;
        }
        if self.created.len() >= MAX_LIVE_COUNTERS {
            self.taint();
            return;
        }
        self.by_name
            .entry(name.clone())
            .or_default()
            .push(Counter { value, step, frame });
        self.created.push(name.clone());
    }

    /// The innermost counter of `name`, instantiated with 0 when none is in scope
    /// (CSS Lists 3 §4.4). `None` only when the counter cap was reached.
    fn innermost(&mut self, name: &Arc<str>) -> Option<&mut Counter> {
        self.note_use(name);
        if !self.by_name.contains_key(name) {
            self.instantiate(name, 0, 1);
        }
        self.by_name.get_mut(name).and_then(|s| s.last_mut())
    }

    /// The name of the `list-item` counter. Most elements do not touch it, so it is made on
    /// first use, once per pass.
    fn list_item(&mut self) -> Arc<str> {
        self.list_item
            .get_or_insert_with(|| Arc::from(LIST_ITEM))
            .clone()
    }

    /// The bytes of computed generated text still allowed in this pass.
    fn dynamic_room(&self) -> usize {
        MAX_DYNAMIC_BYTES - self.dynamic_bytes
    }

    /// Applies the counter properties of an element that generates a box, and returns the
    /// value of its `list-item` counter afterwards (the number of its marker).
    pub fn apply(
        &mut self,
        reset: &[CounterOp],
        increment: &[CounterOp],
        set: &[CounterOp],
        list: &ListInfo,
    ) -> i32 {
        let named_reset = reset.iter().any(|o| &*o.name == LIST_ITEM);
        let named_increment = increment.iter().any(|o| &*o.name == LIST_ITEM);
        let named_set = set.iter().any(|o| &*o.name == LIST_ITEM);
        let implicit_reset = list.reset.is_some() && !named_reset;
        let implicit_increment = list.item && !named_increment;
        let implicit_value = if named_set { None } else { list.value };

        // Assign the lookahead ids or values of the reversed resets of this call.
        let has_dynamic = reset.iter().any(|o| o.reversed && o.value.is_none());
        let mut dynamic_ids: Vec<Option<usize>> = Vec::with_capacity(reset.len());
        let mut dynamic_values: Vec<i32> = Vec::with_capacity(reset.len());
        for op in reset {
            if op.reversed && op.value.is_none() {
                match &mut self.reversed_mode {
                    ReversedMode::Off => {
                        dynamic_ids.push(None);
                        dynamic_values.push(0);
                    }
                    ReversedMode::Record(log) => {
                        let id = log.dynamic_count;
                        log.dynamic_count += 1;
                        dynamic_ids.push(Some(id));
                        dynamic_values.push(0);
                    }
                    ReversedMode::Replay { values, next } => {
                        dynamic_values.push(values.get(*next).copied().unwrap_or(0));
                        *next += 1;
                        dynamic_ids.push(None);
                    }
                }
            } else {
                dynamic_ids.push(None);
                dynamic_values.push(op.value.unwrap_or(0));
            }
        }
        if let ReversedMode::Record(log) = &mut self.reversed_mode
            && (log.started || has_dynamic)
        {
            if !log.started {
                log.start_depth = Some(self.frames.len());
                log.started = true;
            }
            let count = reset.len()
                + increment.len()
                + set.len()
                + usize::from(implicit_reset)
                + usize::from(implicit_increment)
                + usize::from(implicit_value.is_some());
            if log.overflow
                || log.events.len() >= MAX_REVERSED_LOG_EVENTS
                || log.ops.saturating_add(count) > MAX_REVERSED_LOG_OPS
            {
                log.overflow = true;
            } else {
                log.ops = log.ops.saturating_add(count);
                let event = ApplyLog {
                    scope: self.style_scopes.last().map(|s| s.frame),
                    implicit_reset,
                    resets: reset
                        .iter()
                        .zip(&dynamic_ids)
                        .map(|(op, dynamic)| LogReset {
                            name: op.name.clone(),
                            dynamic: *dynamic,
                        })
                        .collect(),
                    increments: increment
                        .iter()
                        .map(|op| LogOp {
                            name: op.name.clone(),
                            value: op.value.unwrap_or(1),
                        })
                        .collect(),
                    sets: set
                        .iter()
                        .map(|op| LogOp {
                            name: op.name.clone(),
                            value: op.value.unwrap_or(0),
                        })
                        .collect(),
                    implicit_increment,
                    implicit_value,
                };
                log.events.push(LogEvent::Apply(Box::new(event)));
            }
        }

        if let Some((value, step)) = list.reset
            && !named_reset
        {
            let list_item = self.list_item();
            self.instantiate(&list_item, value, step);
        }
        for (i, op) in reset.iter().enumerate() {
            let step = if op.reversed { -1 } else { 1 };
            self.instantiate(&op.name, dynamic_values[i], step);
        }
        for op in increment {
            self.increment(&op.name, op.value.unwrap_or(1));
        }
        if list.item && !named_increment {
            let list_item = self.list_item();
            self.increment_list_item(&list_item);
        }
        for op in set {
            self.set(&op.name, op.value.unwrap_or(0));
        }
        if let Some(v) = list.value
            && !named_set
        {
            let list_item = self.list_item();
            self.set_list_item(&list_item, v);
        }
        if list.item {
            let list_item = self.list_item();
            self.innermost(&list_item).map_or(0, |c| c.value)
        } else {
            0
        }
    }

    /// The counter to change by a scoped `counter-increment` / `counter-set` in `name`: inside
    /// a style containment scope, it must have been created inside that scope (a counter from
    /// outside is invisible to them, which create a fresh one instead, CSS Containment 2 §3.4).
    /// Returns `None` when the live counter cap prevents creating one.
    fn scoped_target(&mut self, name: &Arc<str>) -> Option<&mut Counter> {
        self.note_use(name);
        let scope = self.style_scopes.last().map(|s| s.frame)?;
        let inside = self
            .by_name
            .get(name)
            .and_then(|s| s.last())
            .is_some_and(|c| c.frame >= scope);
        if !inside {
            if self.created.len() >= MAX_LIVE_COUNTERS {
                return None;
            }
            self.instantiate(name, 0, 1);
        }
        self.by_name
            .get_mut(name)
            .and_then(|s| s.last_mut())
            .filter(|c| c.frame >= scope)
    }

    fn increment(&mut self, name: &Arc<str>, by: i32) {
        if self.style_scopes.is_empty() {
            if let Some(c) = self.innermost(name) {
                c.value = c.value.saturating_add(by);
            }
        } else if let Some(c) = self.scoped_target(name) {
            c.value = c.value.saturating_add(by);
        }
    }

    fn increment_list_item(&mut self, name: &Arc<str>) {
        if self.style_scopes.is_empty() {
            if let Some(c) = self.innermost(name) {
                let step = c.step;
                c.value = c.value.saturating_add(step);
            }
        } else if let Some(c) = self.scoped_target(name) {
            let step = c.step;
            c.value = c.value.saturating_add(step);
        }
    }

    fn set(&mut self, name: &Arc<str>, value: i32) {
        if self.style_scopes.is_empty() {
            if let Some(c) = self.innermost(name) {
                c.value = value;
            }
        } else if let Some(c) = self.scoped_target(name) {
            c.value = value;
        }
    }

    fn set_list_item(&mut self, name: &Arc<str>, value: i32) {
        if self.style_scopes.is_empty() {
            if let Some(c) = self.innermost(name) {
                c.value = value;
            }
        } else if let Some(c) = self.scoped_target(name) {
            c.value = value;
        }
    }

    /// The text of generated content: `attr` looks up an attribute of the originating element.
    pub fn render<'a>(
        &mut self,
        items: &[ContentItem],
        quotes: &Quotes,
        attr: impl Fn(&str) -> Option<&'a str>,
    ) -> String {
        let mut out = String::new();
        for item in items {
            if out.len() >= MAX_CONTENT_BYTES {
                break;
            }
            if matches!(
                item,
                ContentItem::OpenQuote
                    | ContentItem::CloseQuote
                    | ContentItem::NoOpenQuote
                    | ContentItem::NoCloseQuote
            ) {
                self.note_quotes(self.quote_depth);
            }
            match item {
                ContentItem::Image(_) | ContentItem::ImageSet(_) | ContentItem::Gradient(_) => {}
                ContentItem::Text(t) => {
                    push_capped(&mut out, t, None);
                }
                ContentItem::Counter { name, style } => {
                    let v = self.innermost(name).map_or(0, |c| c.value);
                    let s = self.styles.counter_text(style, v);
                    self.push_dynamic(&mut out, &s);
                }
                ContentItem::Counters {
                    name,
                    separator,
                    style,
                } => {
                    self.note_use_of_all(name);
                    self.innermost(name);
                    let mut s = String::new();
                    if let Some(stack) = self.by_name.get(name) {
                        for (i, c) in stack.iter().enumerate() {
                            if s.len() >= MAX_CONTENT_BYTES {
                                break;
                            }
                            if i > 0 {
                                s.push_str(separator);
                            }
                            s.push_str(&self.styles.counter_text(style, c.value));
                        }
                    }
                    self.push_dynamic(&mut out, &s);
                }
                ContentItem::Attr(n) => {
                    let s = attr(n).unwrap_or("");
                    self.push_dynamic(&mut out, s);
                }
                ContentItem::OpenQuote => {
                    if let Some((open, _)) = quotes.pair(self.quote_depth) {
                        self.push_dynamic(&mut out, open);
                    }
                    self.quote_depth = self.quote_depth.saturating_add(1);
                }
                ContentItem::CloseQuote => {
                    // At depth 0 there is nothing to close: no mark, the depth stays 0.
                    if self.quote_depth > 0 {
                        self.quote_depth -= 1;
                        if let Some((_, close)) = quotes.pair(self.quote_depth) {
                            self.push_dynamic(&mut out, close);
                        }
                    }
                }
                ContentItem::NoOpenQuote => {
                    self.quote_depth = self.quote_depth.saturating_add(1);
                }
                ContentItem::NoCloseQuote => {
                    self.quote_depth = self.quote_depth.saturating_sub(1);
                }
            }
        }
        out
    }

    /// Appends computed text, within the string cap and the document-wide budget.
    fn push_dynamic(&mut self, out: &mut String, s: &str) {
        let room = MAX_DYNAMIC_BYTES - self.dynamic_bytes;
        self.dynamic_bytes += push_capped(out, s, Some(room));
    }
}

/// Clamps an integer accumulated for a reversed counter's starting value to `i32`.
fn clamp_counter(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// One counter in the replay of the lookahead log.
struct SimEntry {
    frame: usize,
    kind: SimKind,
}

enum SimKind {
    /// A counter whose value the starting values do not depend on.
    Opaque,
    /// A reversed counter created by `reversed(<name>)` without an initial value: its starting
    /// value is being accumulated by the algorithm of CSS Lists 3 §4.4.2.
    Dynamic {
        id: usize,
        num: i64,
        last: i64,
        done: bool,
    },
}

/// Replays the logged counter operations to calculate the starting value of every reversed
/// counter that was instantiated without one (CSS Lists 3 §4.4.2), in linear time in the size
/// of the log:
///
/// For each element or pseudo-element that increments this counter in its scope, the negated
/// increment is added to a sum, remembering the last non-zero one; on the first element that
/// sets the counter, its value is added and the calculation stops; the final starting value is
/// the sum plus the remembered increment. Events of a nested counter of the same name or of a
/// style containment scope that creates its own counter are invisible to it, like in box
/// generation.
struct ReversedSim {
    by_name: HashMap<Arc<str>, Vec<SimEntry>>,
    created: Vec<Arc<str>>,
    frames: Vec<usize>,
    results: Vec<Option<i32>>,
}

impl ReversedSim {
    fn new(start_depth: usize, count: usize) -> Self {
        ReversedSim {
            by_name: HashMap::new(),
            created: Vec::new(),
            frames: vec![0; start_depth],
            results: vec![None; count],
        }
    }

    fn finish_dynamic(kind: &SimKind, results: &mut [Option<i32>]) {
        if let SimKind::Dynamic {
            id,
            num,
            last,
            done: false,
        } = kind
        {
            results[*id] = Some(clamp_counter(*num + *last));
        }
    }

    fn instantiate(&mut self, name: &Arc<str>, dynamic: Option<usize>) {
        let frame = self.frames.len();
        let kind = match dynamic {
            Some(id) => SimKind::Dynamic {
                id,
                num: 0,
                last: 0,
                done: false,
            },
            None => SimKind::Opaque,
        };
        if let Some(top) = self.by_name.get_mut(name).and_then(|s| s.last_mut())
            && top.frame == frame
        {
            Self::finish_dynamic(&top.kind, &mut self.results);
            top.kind = kind;
            return;
        }
        if self.created.len() >= MAX_LIVE_COUNTERS {
            return;
        }
        self.by_name
            .entry(name.clone())
            .or_default()
            .push(SimEntry { frame, kind });
        self.created.push(name.clone());
    }

    /// Makes the counter a scoped increment or set at this point would change the innermost
    /// one, as [`Counters::scoped_target`] does.
    fn ensure_target(&mut self, name: &Arc<str>, scope: Option<usize>) {
        let needs = match self.by_name.get(name).and_then(|s| s.last()) {
            None => true,
            Some(top) => scope.is_some_and(|f| top.frame < f),
        };
        if needs {
            self.instantiate(name, None);
        }
    }

    fn pop_frame(&mut self) {
        let Some(mark) = self.frames.pop() else {
            return;
        };
        while self.created.len() > mark {
            let Some(name) = self.created.pop() else {
                break;
            };
            let Some(entry) = self.by_name.get_mut(&name).and_then(|s| s.pop()) else {
                continue;
            };
            Self::finish_dynamic(&entry.kind, &mut self.results);
            if self.by_name.get(&name).is_some_and(|s| s.is_empty()) {
                self.by_name.remove(&name);
            }
        }
    }

    fn finish_all(&mut self) {
        while let Some(name) = self.created.pop() {
            let Some(entry) = self.by_name.get_mut(&name).and_then(|s| s.pop()) else {
                continue;
            };
            Self::finish_dynamic(&entry.kind, &mut self.results);
        }
    }

    fn apply(&mut self, ev: &ApplyLog) {
        if ev.implicit_reset {
            self.instantiate(&Arc::from(LIST_ITEM), None);
        }
        for r in &ev.resets {
            self.instantiate(&r.name, r.dynamic);
        }

        let mut sets: HashMap<Arc<str>, i32> = HashMap::new();
        for op in &ev.sets {
            sets.insert(op.name.clone(), op.value);
        }
        if let Some(v) = ev.implicit_value {
            sets.insert(Arc::from(LIST_ITEM), v);
        }

        let mut increments: HashMap<Arc<str>, i64> = HashMap::new();
        for op in &ev.increments {
            *increments.entry(op.name.clone()).or_insert(0) += i64::from(op.value);
        }
        if ev.implicit_increment {
            *increments.entry(Arc::from(LIST_ITEM)).or_insert(0) -= 1;
        }

        for (name, total) in &increments {
            let will_set = sets.contains_key(name);
            self.ensure_target(name, ev.scope);
            let Some(entry) = self.by_name.get_mut(name).and_then(|s| s.last_mut()) else {
                continue;
            };
            if let SimKind::Dynamic {
                num, last, done, ..
            } = &mut entry.kind
                && !*done
            {
                let negated = -total;
                if negated != 0 {
                    *last = negated;
                }
                if !will_set {
                    *num += negated;
                }
            }
        }

        for (name, value) in &sets {
            self.ensure_target(name, ev.scope);
            let Some(entry) = self.by_name.get_mut(name).and_then(|s| s.last_mut()) else {
                continue;
            };
            if let SimKind::Dynamic {
                id,
                num,
                last,
                done,
            } = &mut entry.kind
                && !*done
            {
                let v = clamp_counter(*num + i64::from(*value) + *last);
                *done = true;
                self.results[*id] = Some(v);
            }
        }
    }
}

/// Calculates the starting values of the dynamic reversed counters recorded in `log`.
fn solve_reversed_log(log: &ReversedLog) -> Vec<i32> {
    let mut sim = ReversedSim::new(log.start_depth.unwrap_or(0), log.dynamic_count);
    for event in &log.events {
        match event {
            LogEvent::FrameEnter => {
                let mark = sim.created.len();
                sim.frames.push(mark);
            }
            LogEvent::FrameExit => sim.pop_frame(),
            LogEvent::Apply(ev) => sim.apply(ev),
        }
    }
    sim.finish_all();
    sim.results.into_iter().map(|v| v.unwrap_or(0)).collect()
}

/// Appends `s` to `out` up to [`MAX_CONTENT_BYTES`] (and `limit` bytes of `s`), cut at a
/// character boundary; returns the bytes appended.
fn push_capped(out: &mut String, s: &str, limit: Option<usize>) -> usize {
    let room = MAX_CONTENT_BYTES.saturating_sub(out.len());
    let mut cut = s.len().min(room).min(limit.unwrap_or(usize::MAX));
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    out.push_str(&s[..cut]);
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_css::ListStyleType;

    fn op(name: &str, value: i32) -> CounterOp {
        CounterOp {
            name: Arc::from(name),
            value: Some(value),
            reversed: false,
        }
    }

    fn counter(name: &str) -> ContentItem {
        ContentItem::Counter {
            name: Arc::from(name),
            style: ListStyleType::Decimal,
        }
    }

    fn counters(name: &str, sep: &str) -> ContentItem {
        ContentItem::Counters {
            name: Arc::from(name),
            separator: Arc::from(sep),
            style: ListStyleType::Decimal,
        }
    }

    fn show(c: &mut Counters, items: &[ContentItem]) -> String {
        c.render(items, &Quotes::Auto, |_| None)
    }

    fn none() -> ListInfo {
        ListInfo::default()
    }

    #[test]
    fn scopes_nest_and_end_with_the_frame() {
        let mut c = Counters::new();
        c.apply(&[op("a", 1)], &[], &[], &none());
        c.enter_frame();
        c.apply(&[op("a", 5)], &[], &[], &none());
        c.enter_frame();
        assert_eq!(show(&mut c, &[counters("a", ".")]), "1.5");
        c.exit_frame();
        assert_eq!(show(&mut c, &[counters("a", ".")]), "1.5");
        c.exit_frame();
        assert_eq!(show(&mut c, &[counters("a", ".")]), "1");
    }

    #[test]
    fn a_reset_in_the_same_frame_replaces() {
        let mut c = Counters::new();
        c.enter_frame();
        c.apply(&[op("a", 1)], &[], &[], &none());
        c.apply(&[op("a", 2)], &[], &[], &none());
        assert_eq!(show(&mut c, &[counters("a", ".")]), "2");
        c.exit_frame();
        // Gone with the frame: a use instantiates a fresh counter at 0.
        assert_eq!(show(&mut c, &[counter("a")]), "0");
    }

    #[test]
    fn increments_saturate_and_instantiate() {
        let mut c = Counters::new();
        c.apply(&[], &[op("a", i32::MAX), op("a", i32::MAX)], &[], &none());
        assert_eq!(show(&mut c, &[counter("a")]), i32::MAX.to_string());
        c.apply(&[], &[op("b", i32::MIN), op("b", -5)], &[], &none());
        assert_eq!(show(&mut c, &[counter("b")]), i32::MIN.to_string());
        c.apply(&[], &[], &[op("c", 3)], &none());
        assert_eq!(show(&mut c, &[counter("c")]), "3");
    }

    #[test]
    fn live_counters_are_capped() {
        let mut c = Counters::new();
        c.enter_frame();
        let names: Vec<CounterOp> = (0..MAX_LIVE_COUNTERS + 10)
            .map(|i| op(&format!("n{i}"), 1))
            .collect();
        c.apply(&names, &[], &[], &none());
        assert_eq!(c.created.len(), MAX_LIVE_COUNTERS);
        assert_eq!(c.by_name.len(), MAX_LIVE_COUNTERS);
        // A counter over the cap is not created: it reads as 0 and increments are ignored.
        let over = format!("n{}", MAX_LIVE_COUNTERS + 5);
        c.apply(&[], &[op(&over, 4)], &[], &none());
        assert_eq!(show(&mut c, &[counter(&over)]), "0");
        c.exit_frame();
        assert!(c.by_name.is_empty() && c.created.is_empty());
    }

    #[test]
    fn output_is_capped_per_string_and_per_document() {
        let mut c = Counters::new();
        // 300 nested counters with a long separator.
        for _ in 0..300 {
            c.enter_frame();
            c.apply(&[op("a", 1)], &[], &[], &none());
        }
        let long = "x".repeat(250);
        let s = show(&mut c, &[counters("a", &long)]);
        assert!(s.len() <= MAX_CONTENT_BYTES);
        // The document-wide budget: once spent, computed items generate nothing.
        let mut c = Counters::new();
        c.dynamic_bytes = MAX_DYNAMIC_BYTES - 2;
        assert_eq!(show(&mut c, &[counter("q"), counter("q")]), "00");
        assert_eq!(show(&mut c, &[counter("q")]), "");
        // Literal text is not charged.
        assert_eq!(show(&mut c, &[ContentItem::Text(Arc::from("lit"))]), "lit");
    }

    #[test]
    fn quote_depth_is_document_wide_and_never_negative() {
        let mut c = Counters::new();
        let q = |c: &mut Counters, i: ContentItem| c.render(&[i], &Quotes::Auto, |_| None);
        assert_eq!(q(&mut c, ContentItem::CloseQuote), "");
        assert_eq!(q(&mut c, ContentItem::OpenQuote), "\u{201C}");
        assert_eq!(q(&mut c, ContentItem::OpenQuote), "\u{2018}");
        assert_eq!(q(&mut c, ContentItem::OpenQuote), "\u{2018}");
        assert_eq!(q(&mut c, ContentItem::CloseQuote), "\u{2019}");
        assert_eq!(q(&mut c, ContentItem::NoCloseQuote), "");
        assert_eq!(q(&mut c, ContentItem::CloseQuote), "\u{201D}");
        assert_eq!(q(&mut c, ContentItem::NoCloseQuote), "");
        assert_eq!(q(&mut c, ContentItem::NoCloseQuote), "");
        assert_eq!(q(&mut c, ContentItem::CloseQuote), "");
        // `quotes: none`: nothing is generated, but the depth moves.
        let r = |c: &mut Counters, i: ContentItem| c.render(&[i], &Quotes::None, |_| None);
        assert_eq!(r(&mut c, ContentItem::OpenQuote), "");
        assert_eq!(q(&mut c, ContentItem::CloseQuote), "\u{201D}");
    }

    fn reversed_op(name: &str, value: Option<i32>) -> CounterOp {
        CounterOp {
            name: Arc::from(name),
            value,
            reversed: true,
        }
    }

    #[test]
    fn reversed_counters_descend_and_keep_their_step() {
        let mut c = Counters::new();
        c.apply(
            &[reversed_op("a", Some(10))],
            &[op("a", -1)],
            &[op("a", 4), op("a", 7)],
            &none(),
        );
        assert_eq!(show(&mut c, &[counter("a")]), "7");
        c.apply(&[], &[op("a", -2)], &[], &none());
        assert_eq!(show(&mut c, &[counter("a")]), "5");
        // A reversed `list-item` counter counts down on implicit list-item increments.
        let li = ListInfo {
            item: true,
            ..ListInfo::default()
        };
        let mut c = Counters::new();
        c.apply(&[reversed_op("list-item", Some(5))], &[], &[], &none());
        c.enter_frame();
        assert_eq!(c.apply(&[], &[], &[], &li), 4);
        assert_eq!(c.apply(&[], &[], &[], &li), 3);
        c.exit_frame();
    }

    #[test]
    fn reversed_start_values_are_calculated_from_the_scope() {
        // One reversed counter on the element itself, with increments on the element and on
        // its two pseudo-elements: the starting value makes the last one end at 3.
        let mut c = Counters::recording_with_styles(Arc::default());
        c.apply(&[reversed_op("foo", None)], &[op("foo", -1)], &[], &none());
        c.enter_frame();
        c.apply(&[], &[op("foo", -2)], &[], &none());
        c.apply(&[], &[op("foo", -3)], &[], &none());
        c.exit_frame();
        let values = c.recorded_reversed_values().unwrap();
        assert_eq!(values, vec![9]);
        let mut r = Counters::replaying_with_styles(Arc::default(), values);
        r.apply(&[reversed_op("foo", None)], &[op("foo", -1)], &[], &none());
        assert_eq!(show(&mut r, &[counter("foo")]), "8");
        r.enter_frame();
        r.apply(&[], &[op("foo", -2)], &[], &none());
        assert_eq!(show(&mut r, &[counter("foo")]), "6");
        r.apply(&[], &[op("foo", -3)], &[], &none());
        assert_eq!(show(&mut r, &[counter("foo")]), "3");
        r.exit_frame();

        // A nested reversed counter shadows the outer one for the rest of its frame, and
        // `counter-set` stops the calculation.
        let mut c = Counters::recording_with_styles(Arc::default());
        c.apply(&[reversed_op("foo", None)], &[], &[], &none());
        c.enter_frame();
        c.apply(&[reversed_op("foo", None)], &[], &[], &none());
        c.enter_frame();
        c.apply(&[], &[op("foo", -1)], &[], &none());
        c.exit_frame();
        c.apply(&[], &[op("foo", -2)], &[], &none());
        c.exit_frame();
        let values = c.recorded_reversed_values().unwrap();
        assert_eq!(values, vec![0, 5]);
        let mut r = Counters::replaying_with_styles(Arc::default(), values);
        r.apply(&[reversed_op("foo", None)], &[], &[], &none());
        r.enter_frame();
        r.apply(&[reversed_op("foo", None)], &[], &[], &none());
        r.enter_frame();
        r.apply(&[], &[op("foo", -1)], &[], &none());
        assert_eq!(show(&mut r, &[counters("foo", ".")]), "0.4");
        r.exit_frame();
        r.apply(&[], &[op("foo", -2)], &[], &none());
        assert_eq!(show(&mut r, &[counters("foo", ".")]), "0.2");
        r.exit_frame();
        // `counter-set` stops the calculation at its element.
        let mut c = Counters::recording_with_styles(Arc::default());
        c.apply(&[reversed_op("g", None)], &[], &[], &none());
        c.enter_frame();
        c.apply(&[], &[op("g", -1)], &[], &none());
        c.apply(&[], &[], &[op("g", 10)], &none());
        c.apply(&[], &[op("g", -5)], &[], &none());
        c.exit_frame();
        assert_eq!(c.recorded_reversed_values().unwrap(), vec![12]);
    }

    #[test]
    fn list_item_defaults_and_overrides() {
        let mut c = Counters::new();
        let li = ListInfo {
            item: true,
            ..ListInfo::default()
        };
        let ol = ListInfo {
            reset: Some((0, 1)),
            ..ListInfo::default()
        };
        c.apply(&[], &[], &[], &ol);
        c.enter_frame();
        assert_eq!(c.apply(&[], &[], &[], &li), 1);
        assert_eq!(c.apply(&[], &[], &[], &li), 2);
        // An explicit reset of `list-item` on the list wins over the implicit one.
        let mut c = Counters::new();
        c.apply(&[op("list-item", 7)], &[], &[], &ol);
        c.enter_frame();
        assert_eq!(c.apply(&[], &[], &[], &li), 8);
        // Naming `list-item` in counter-increment replaces the implicit increment.
        assert_eq!(c.apply(&[], &[op("list-item", 10)], &[], &li), 18);
        // `counter-set` beats `li value`.
        let with_value = ListInfo {
            value: Some(9),
            ..ListInfo::default()
        };
        let v = ListInfo {
            item: true,
            ..with_value
        };
        assert_eq!(c.apply(&[], &[], &[op("list-item", 3)], &v), 3);
    }
}
