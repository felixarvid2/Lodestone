//! `document.open()`, `document.write()` and `document.close()` (HTML §8.4).
//!
//! While the page's parser waits for a script, what that writes is the parser's next input: the
//! host takes it. Otherwise `open()` empties the document and starts a parser of its own, which
//! gets what is written, runs the scripts in it, and ends at `close()`.
//!
//! `write()` alone opens the document of a frame or one without a window, as in a browser, but never
//! the page itself or the document whose script is running: only old scripts that expect to run during the parse do
//! that, and the page would be lost.

use std::rc::Rc;

use boa_engine::{Context, JsResult};
use lode_dom::{Document, NodeId};
use lode_html::{Parser, ParserOptions, Step};

use super::{MAX_DOC_NODES, ReadyState, Shared, scripts, windows};

/// The most that is written in one document, in all.
const MAX_WRITTEN: usize = 4 << 20;
/// The function that goes on with a parse that waited for a script.
pub(super) const RESUME: &str = "__lodeWritten";

#[derive(Default)]
pub(super) struct InsertionPoint {
    /// What the script that a parser waits for wrote.
    open: Option<String>,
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
    parser: Parser,
    /// `document.close()` was called.
    closing: bool,
    /// One of its scripts runs, or its parser does.
    busy: bool,
    /// The script that the host loads, before which nothing more is parsed.
    waits: Option<NodeId>,
}

impl crate::JsCtx<'_> {
    /// The parser is about to run a script it made: `document.write()` has a place to write.
    pub fn open_insertion_point(&mut self) {
        if let Some(s) = &self.dom {
            s.insertion.borrow_mut().open = Some(String::new());
        }
    }

    /// The script is done. What it wrote is the parser's next input.
    pub fn close_insertion_point(&mut self) -> Option<String> {
        let mut point = self.dom.as_ref()?.insertion.borrow_mut();
        point.open.take().filter(|s| !s.is_empty())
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
    if let Some(mut stream) = point.stream.take() {
        stream.parser.release(&mut doc);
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
        parser: Parser::open(options),
        closing: false,
        busy: false,
        waits: None,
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
    {
        let point = &mut *s.insertion.borrow_mut();
        let total = point.total + text.len();
        let place = match (&mut point.open, &mut point.stream) {
            (Some(open), _) => Place::Script(open),
            (None, Some(stream)) if !stream.closing => Place::End(&mut stream.parser),
            _ => return Ok(()),
        };
        if total > MAX_WRITTEN {
            let message = "too much written with document.write()";
            return Err(s.exc("QuotaExceededError", message));
        }
        match place {
            Place::Script(open) => open.push_str(text),
            Place::End(parser) => parser.push(text),
        }
        point.total = total;
    }
    pump(s, ctx)
}

enum Place<'a> {
    Script(&'a mut String),
    End(&'a mut Parser),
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
            stream.parser.release(&mut doc);
            point.stream = None;
            return Err(s.exc(
                "QuotaExceededError",
                "too much written with document.write()",
            ));
        }
        let id = match stream.parser.run(&mut doc) {
            Step::Script(id, _) => id,
            Step::More if stream.closing => {
                stream.parser.finish();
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
        point.open = Some(String::new());
        drop((doc, point));
        let result = scripts::run(s, &limits, &runner, id, script, ctx);
        let mut point = s.insertion.borrow_mut();
        let written = point.open.take().unwrap_or_default();
        if let Some(stream) = &mut point.stream {
            stream.busy = false;
            stream.parser.insert(&written);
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
