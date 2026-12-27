//! `document.open()`, `document.write()` and `document.close()` (HTML §8.4).
//!
//! While the page's parser waits for a script, it is lent to what that script writes: the text is
//! parsed at once, and the scripts in it run, up to the first one that is not loaded or that a
//! style sheet written before it holds up. The host goes on from there when the script is done.
//!
//! Otherwise `open()` empties the document and starts a parser of its own, which gets what is
//! written, runs the scripts in it, and ends at `close()`.
//!
//! `write()` alone opens the document of a frame or one without a window, as in a browser, but
//! never the page itself or the document whose script is running: only old scripts that expect to
//! run during the parse do that, and the page would be lost.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{Context, JsResult};
use lode_dom::{Document, NodeData, NodeId};
use lode_html::{Parser, ParserOptions, ScriptStart, Step};

use super::{MAX_DOC_NODES, ReadyState, Shared, scripts, windows};

/// The most that is written in one document, in all.
const MAX_WRITTEN: usize = 4 << 20;
/// The function that goes on with a parse that waited for a script.
pub(super) const RESUME: &str = "__lodeWritten";

/// The text (when there is no `src`) and `src` of a `<script>`.
pub type ScriptSource = (String, Option<String>);

/// The source of the script `id` as the document has it now.
pub fn script_source(doc: &Document, id: NodeId) -> ScriptSource {
    let src = doc
        .element(id)
        .and_then(|el| el.attr("src"))
        .map(str::to_owned);
    let mut text = String::new();
    if src.is_none() {
        for c in doc.children(id) {
            if let NodeData::Text(t) = doc.data(c) {
                text.push_str(t);
            }
        }
    }
    (text, src)
}

/// A script (or module preload link) that a parser stopped at, as it made it.
#[derive(Debug)]
pub struct ParsedScript {
    pub id: NodeId,
    pub start: Option<ScriptStart>,
    pub source: ScriptSource,
}

/// The place where a script that a parser waits for writes.
struct Writing {
    parser: Rc<RefCell<Parser>>,
    /// See [`Parser::begin_writing`].
    begun: bool,
    /// How many `link` elements the parser had made: a script after another one waits for that.
    links: usize,
    /// The first script in what was written that does not run yet. What comes after it waits.
    stopped: Option<ParsedScript>,
}

impl Writing {
    fn new(parser: Rc<RefCell<Parser>>, links: usize) -> Self {
        Writing {
            parser,
            begun: false,
            links,
            stopped: None,
        }
    }

    /// Puts `text` before the rest of the input.
    fn push(&mut self, text: &str) {
        let mut parser = self.parser.borrow_mut();
        self.begun = self.begun || parser.begin_writing();
        if self.begun {
            parser.push(text);
        }
    }

    /// Parses what is there, unless an earlier script in the written text is in the way.
    fn parse(&mut self, doc: &mut Document) {
        if self.begun
            && self.stopped.is_none()
            && let Step::Script(id, start) = self.parser.borrow_mut().run(doc)
        {
            self.stopped = Some(ParsedScript {
                id,
                start,
                source: script_source(doc, id),
            });
        }
    }

    /// The script that writes is done. The first script in what it wrote is next.
    fn end(self) -> Option<ParsedScript> {
        if self.begun {
            self.parser.borrow_mut().end_writing();
        }
        self.stopped
    }
}

#[derive(Default)]
pub(super) struct InsertionPoint {
    open: Option<Writing>,
    total: usize,
    /// The parser that `document.open()` made.
    stream: Option<Box<Stream>>,
    /// It is at the end, which the host has not heard of.
    ended: bool,
    /// `document.open()` emptied the document since the host asked.
    anew: bool,
    /// How many times `document.open()` emptied it.
    pub(super) opens: u32,
}

struct Stream {
    parser: Rc<RefCell<Parser>>,
    /// `document.close()` was called.
    closing: bool,
    /// One of its scripts runs, or its parser does.
    busy: bool,
    /// The script that the host loads, before which nothing more is parsed.
    waits: Option<NodeId>,
    /// A script that it is at already.
    next: Option<NodeId>,
}

impl crate::JsCtx<'_> {
    /// The host's `parser` is about to run a script it made: `document.write()` writes there.
    pub fn open_insertion_point(&mut self, parser: Rc<RefCell<Parser>>) {
        if let Some(s) = &self.dom {
            let links = parser.borrow().links();
            s.insertion.borrow_mut().open = Some(Writing::new(parser, links));
        }
    }

    /// The script is done. The parser is the host's again, and may be at a script in what was
    /// written, which is next.
    pub fn close_insertion_point(&mut self) -> Option<ParsedScript> {
        self.dom.as_ref()?.insertion.borrow_mut().open.take()?.end()
    }

    /// The external script that the parser of a document that script writes waits for.
    pub fn written_waits(&self) -> Option<NodeId> {
        let point = self.dom.as_ref()?.insertion.borrow();
        point.stream.as_ref()?.waits
    }

    /// Goes on with what script wrote after [`JsCtx::written_waits`], which ran or will not.
    /// The call that does it, to run as a script.
    pub fn resume_written(&mut self) -> String {
        if let Some(s) = &self.dom
            && let Some(stream) = &mut s.insertion.borrow_mut().stream
        {
            stream.waits = None;
        }
        format!("{RESUME}()")
    }

    /// Whether `document.open()` emptied the document since the last call: a parser that was
    /// in the middle of it is done with.
    pub fn take_opened_anew(&mut self) -> bool {
        (self.dom.as_ref()).is_some_and(|s| std::mem::take(&mut s.insertion.borrow_mut().anew))
    }

    /// Whether a document that script wrote came to its end since the last call.
    pub fn take_written_end(&mut self) -> bool {
        (self.dom.as_ref()).is_some_and(|s| std::mem::take(&mut s.insertion.borrow_mut().ended))
    }
}

/// `document.open()`, unless a parser is in the middle of the document.
pub(super) fn open(s: &Rc<Shared>) -> JsResult<()> {
    let mut doc = s.doc_mut()?;
    let mut point = s.insertion.borrow_mut();
    let parses = point.open.is_some()
        || point.stream.as_ref().is_some_and(|stream| stream.busy)
        || s.ready.get() == ReadyState::Loading
            && point.stream.is_none()
            && s.scripts.borrow().current.is_some();
    if parses || !s.events.clear_for_open(&doc) {
        return Ok(());
    }
    if let Some(stream) = point.stream.take() {
        stream.parser.borrow_mut().release(&mut doc);
    }
    let root = doc.root();
    while let Some(child) = doc.node(root).first_child() {
        doc.detach(child);
    }
    s.ready.set(ReadyState::Loading);
    s.opened.set(true);
    *point = InsertionPoint {
        anew: true,
        opens: point.opens.wrapping_add(1),
        ..InsertionPoint::default()
    };
    doc.set_quirks_mode(false);
    let options = ParserOptions {
        scripting: s.scripting(),
        ..Default::default()
    };
    point.stream = Some(Box::new(Stream {
        parser: Rc::new(RefCell::new(Parser::open(options))),
        closing: false,
        busy: false,
        waits: None,
        next: None,
    }));
    Ok(())
}

pub(super) fn write(s: &Rc<Shared>, text: &str, ctx: &mut Context) -> JsResult<()> {
    let nowhere = {
        let point = s.insertion.borrow();
        point.open.is_none() && point.stream.is_none()
    };
    if nowhere {
        if s.scripting() && !is_frame(s) || s.scripts.borrow().current.is_some() {
            return Ok(());
        }
        open(s)?;
    }
    let at_script = {
        let point = &mut *s.insertion.borrow_mut();
        let total = point.total + text.len();
        let ends = matches!(&point.stream, Some(stream) if !stream.closing);
        if point.open.is_none() && !ends {
            return Ok(());
        }
        let doc = s.doc()?;
        if total > MAX_WRITTEN || doc.live_count() > MAX_DOC_NODES {
            let message = "too much written with document.write()";
            return Err(s.exc("QuotaExceededError", message));
        }
        point.total = total;
        match (&mut point.open, &mut point.stream) {
            (Some(open), _) => open.push(text),
            (None, Some(stream)) => stream.parser.borrow_mut().push(text),
            (None, None) => {}
        }
        point.open.is_some()
    };
    match at_script {
        true => parse_written(s, ctx),
        false => pump(s, ctx),
    }
}

/// Parses what the script that a parser waits for wrote, and runs the scripts in it.
fn parse_written(s: &Rc<Shared>, ctx: &mut Context) -> JsResult<()> {
    loop {
        let mut doc = s.doc_mut()?;
        let mut point = s.insertion.borrow_mut();
        let Some(open) = &mut point.open else {
            return Ok(());
        };
        open.parse(&mut doc);
        let ready = open.parser.borrow().links() == open.links;
        let Some((id, (script, limits, runner))) = (open.stopped.as_ref())
            .filter(|next| ready && doc.is_element(next.id, "script"))
            .and_then(|next| Some((next.id, s.scripts.borrow().start(&doc, next.id)?)))
        else {
            return Ok(());
        };
        let inner = Writing::new(open.parser.clone(), open.links);
        let outer = point.open.replace(inner);
        drop((doc, point));
        let result = scripts::run(s, &limits, &runner, id, script, ctx);
        let mut point = s.insertion.borrow_mut();
        let stopped = std::mem::replace(&mut point.open, outer).and_then(Writing::end);
        if let Some(open) = &mut point.open {
            open.stopped = stopped;
        }
        drop(point);
        result?;
    }
}

/// `document.close()`.
pub(super) fn close(s: &Rc<Shared>, ctx: &mut Context) -> JsResult<()> {
    let writes = {
        let mut point = s.insertion.borrow_mut();
        point.stream.as_mut().map(|stream| stream.closing = true)
    };
    if writes.is_some() {
        return pump(s, ctx);
    }
    if s.opened.replace(false) {
        s.ready.set(ReadyState::Complete);
    }
    Ok(())
}

fn is_frame(s: &Shared) -> bool {
    s.scripting() && windows::host_of(s).is_some_and(|host| host.parent_of(host.own()).is_some())
}

/// Parses as far as what is there goes, and runs the scripts in it.
pub(super) fn pump(s: &Rc<Shared>, ctx: &mut Context) -> JsResult<()> {
    loop {
        let mut doc = s.doc_mut()?;
        let mut point = s.insertion.borrow_mut();
        let Some(stream) = &mut point.stream else {
            return Ok(());
        };
        if stream.busy || stream.waits.is_some() {
            return Ok(());
        }
        if doc.live_count() > MAX_DOC_NODES {
            stream.parser.borrow_mut().release(&mut doc);
            point.stream = None;
            return Err(s.exc(
                "QuotaExceededError",
                "too much written with document.write()",
            ));
        }
        let step = match stream.next.take() {
            Some(id) => Step::Script(id, None),
            None => stream.parser.borrow_mut().run(&mut doc),
        };
        let id = match step {
            Step::Script(id, _) => id,
            Step::More if stream.closing => {
                stream.parser.borrow_mut().finish();
                continue;
            }
            Step::More => return Ok(()),
            Step::End => {
                point.stream = None;
                s.opened.set(false);
                // The host says when a frame has loaded.
                point.ended = is_frame(s);
                s.ready.set(if point.ended {
                    ReadyState::Interactive
                } else {
                    ReadyState::Complete
                });
                return Ok(());
            }
        };
        if !s.scripting() {
            continue;
        }
        let is_script = doc.is_element(id, "script");
        let Some((script, limits, runner)) = is_script
            .then(|| s.scripts.borrow().start(&doc, id))
            .flatten()
        else {
            if is_script && blocks(&doc, id) {
                stream.waits = Some(id);
            }
            s.scripts.borrow_mut().hand_over(id);
            continue;
        };
        stream.busy = true;
        let links = stream.parser.borrow().links();
        point.open = Some(Writing::new(stream.parser.clone(), links));
        drop((doc, point));
        let result = scripts::run(s, &limits, &runner, id, script, ctx);
        let mut point = s.insertion.borrow_mut();
        let stopped = point.open.take().and_then(Writing::end);
        if let Some(stream) = &mut point.stream {
            stream.busy = false;
            stream.next = stopped.map(|script| script.id);
        }
        result?;
    }
}

/// Whether the parser waits for the external script `id`.
fn blocks(doc: &Document, id: NodeId) -> bool {
    let has = |name| doc.element(id).is_some_and(|e| e.attr(name).is_some());
    let module = (doc.element(id).and_then(|e| e.attr("type")))
        .is_some_and(|t| t.trim().eq_ignore_ascii_case("module"));
    has("src") && !has("async") && !has("defer") && !module
}
