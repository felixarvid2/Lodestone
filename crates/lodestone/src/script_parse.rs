//! The parser of a page with scripts, which can stop at a script so that the page is shown.
//!
//! A script holds the parser up: what comes after it must not be there when it runs. While the
//! parser waits for the network, the page as far as it goes can be shown. So the parse of a page
//! whose files are fetched on the pool does not wait at such a script once the body has something
//! to show. The page is built from the document so far, and the parser goes on in the pumps that
//! follow ([`ScriptHost::finish_ready`]), before the deferred scripts. What it adds then reaches
//! the page like anything that a script adds. Nothing after the script is parsed until it ran, so
//! scripts see the same document as without this.
//!
//! The same goes for a parse that has taken a while, with the scripts it ran: it stops before the
//! next one.
//!
//! The parser also stops before a script when it made a `<link>` since the page was last brought
//! up to date: the page has to request the sheet, and the script waits for that sheet.

use std::cell::RefCell;
use std::rc::Rc;
use std::task::Poll;
use std::time::{Duration, Instant};

use lode_dom::{Document, NodeData, NodeId};
use lode_html::{ParserOptions, ScriptStart, Step};

use crate::script::ScriptHost;

/// When the parser stops at a script that is not there, instead of waiting for it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Pausing {
    #[default]
    Never,
    /// Once there is something to show.
    Content,
    /// The page is there already.
    Always,
}

/// Parses the document of a frame as far as its first script. The rest is parsed when the frame's
/// scripts run (see `frame_script`); `None` when there is none.
pub(crate) fn begin(html: &str, options: ParserOptions) -> (Document, Option<Box<Paused>>) {
    let mut parser = lode_html::Parser::new(html, options);
    let mut document = Document::new();
    let paused = match parser.run(&mut document) {
        Step::Script(node, at) => Some(Box::new(Paused {
            links: parser.links(),
            at: At::Script(node, at),
            parser: Rc::new(RefCell::new(parser)),
        })),
        Step::End | Step::More => None,
    };
    (document, paused)
}

/// The parser of a page that is shown before all of it is parsed.
pub(crate) struct Paused {
    parser: Rc<RefCell<lode_html::Parser>>,
    at: At,
    /// The `<link>` elements that the page has been brought up to date with.
    links: usize,
}

/// Where a parser stopped.
enum At {
    /// At a script that is being fetched.
    Fetch(NodeId),
    /// Before a script.
    Script(NodeId, Option<ScriptStart>),
}

/// What [`ScriptHost::finish_ready`] left.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    /// Nothing that can be done now. When a script is missing, its arrival wakes the embedder.
    Rest,
    /// More to do in the next pump.
    Again,
    /// The same, once the page has taken in the `<link>` elements that the parser made.
    Links,
}

/// The time after which the parser stops before the next script, when there is something to show.
const LONG_PARSE: Duration = Duration::from_millis(50);

/// Elements looked at for something to show, at most.
const MAX_LOOKED_AT: usize = 4096;

/// Whether the body of `doc` has something that can be seen, as far as its elements tell.
fn shows_something(doc: &Document) -> bool {
    let Some(body) = doc.body() else {
        return false;
    };
    doc.descendants(body)
        .take(MAX_LOOKED_AT)
        .any(|n| match doc.data(n) {
            NodeData::Text(text) => {
                text.bytes().any(|b| !b.is_ascii_whitespace())
                    && doc
                        .dom_parent(n)
                        .and_then(|p| doc.element(p))
                        .is_some_and(|e| {
                            !matches!(&*e.name, "script" | "style" | "noscript" | "title")
                        })
            }
            NodeData::Element(e) => matches!(&*e.name, "img" | "video" | "canvas" | "input"),
            _ => false,
        })
}

impl ScriptHost {
    /// Parses `html` and runs its scripts, to its end or to where the parser stops (see the
    /// module). Returns the parse errors so far too.
    pub(crate) fn parse(&mut self, html: &str) -> lode_html::ParseOutput {
        let parser = Rc::new(RefCell::new(lode_html::Parser::new(
            html,
            ParserOptions {
                scripting: true,
                ..Default::default()
            },
        )));
        let mut document = Document::new();
        document.set_charset(self.charset);
        let begun = Instant::now();
        while let Step::Script(node, start) = self.next_step(&parser, &mut document) {
            // What the parser made, before other scripts can change it.
            self.note_parsed(&document, node, start);
            if begun.elapsed() >= LONG_PARSE && self.may_pause(&document) {
                let errors = self.pause(parser, At::Script(node, start));
                return lode_html::ParseOutput { document, errors };
            }
            self.lend(&parser, &mut document, |host, doc| {
                host.script_ended(doc, node, start)
            });
            if let Some(id) = self.awaited.take() {
                let errors = self.pause(parser, At::Fetch(id));
                return lode_html::ParseOutput { document, errors };
            }
        }
        let errors = parser.borrow_mut().take_errors();
        lode_html::ParseOutput { document, errors }
    }

    /// Keeps `parser`, which stopped. Returns the parse errors so far.
    fn pause(
        &mut self,
        parser: Rc<RefCell<lode_html::Parser>>,
        at: At,
    ) -> Vec<lode_html::ParseError> {
        let errors = parser.borrow_mut().take_errors();
        let links = parser.borrow().links();
        self.pausing = Pausing::Always;
        self.paused = Some(Box::new(Paused { links, at, parser }));
        errors
    }

    /// Whether the page's parser stopped before the end.
    pub(crate) fn parse_paused(&self) -> bool {
        self.paused.is_some()
    }

    /// The parser got to the script `id`, which is being fetched.
    pub(crate) fn parser_needs(&mut self, doc: &mut Document, id: NodeId) {
        let mut done = self.poll_script(id);
        if done.is_pending() && self.may_pause(doc) {
            // Without its sheets the page is not shown either.
            self.wait_for_sheets(doc);
            done = self.poll_script(id);
            if done.is_pending() {
                self.awaited = Some(id);
                return;
            }
        }
        let done = match done {
            Poll::Ready(done) => done,
            Poll::Pending => self.loader.as_mut().map(|l| l.wait(id)),
        };
        self.log_refusal();
        if let Some(done) = done {
            self.completed(doc, done);
        }
    }

    fn poll_script(&mut self, id: NodeId) -> Poll<Option<crate::script_loader::Completion>> {
        self.loader
            .as_mut()
            .map_or(Poll::Ready(None), |l| l.poll(id))
    }

    fn may_pause(&self, doc: &Document) -> bool {
        match self.pausing {
            Pausing::Never => false,
            Pausing::Always => true,
            // A script that scrolled needs the page as long as it will be.
            Pausing::Content => !self.initial_scroll.borrow().moved() && shows_something(doc),
        }
    }

    /// Goes on with the parse for about `budget`. `None` when it is over, or was never paused,
    /// and the deferred scripts can run.
    pub(crate) fn parse_on(&mut self, doc: &mut Document, budget: Duration) -> Option<Turn> {
        if self.paused.is_some()
            && (self.el.as_mut()).is_some_and(|el| el.js_mut().take_opened_anew())
        {
            // Another document's script writes this one from the start.
            self.abandon_parse(doc);
        }
        let mut paused = self.paused.take()?;
        let start = Instant::now();
        let turn = loop {
            if start.elapsed() >= budget {
                break Turn::Again;
            }
            let wrote = match paused.at {
                At::Fetch(id) => {
                    let Poll::Ready(done) = self.poll_script(id) else {
                        break Turn::Rest;
                    };
                    self.log_refusal();
                    if let Some(done) = done {
                        self.lend(&paused.parser, doc, |host, doc| {
                            host.script_arrived(doc, done)
                        });
                    }
                    true
                }
                At::Script(node, at) => {
                    self.lend(&paused.parser, doc, |host, doc| {
                        host.script_ended(doc, node, at)
                    });
                    match self.awaited.take() {
                        Some(id) => {
                            paused.at = At::Fetch(id);
                            false
                        }
                        None => true,
                    }
                }
            };
            if !wrote {
                continue;
            }
            match self.next_step(&paused.parser, doc) {
                Step::Script(node, at) => {
                    self.note_parsed(doc, node, at);
                    paused.at = At::Script(node, at);
                    let links = paused.parser.borrow().links();
                    if std::mem::replace(&mut paused.links, links) != links {
                        break Turn::Links;
                    }
                }
                Step::End | Step::More => {
                    let new_links = paused.parser.borrow().links() != paused.links;
                    self.parse_ended(doc, &paused.parser);
                    // The deferred scripts wait for their sheets too.
                    return new_links.then_some(Turn::Links);
                }
            }
        };
        self.paused = Some(paused);
        Some(turn)
    }

    /// The first run of the scripts of a frame, whose parser stopped at the first of them.
    pub(crate) fn start_frame(&mut self, doc: &mut Document) {
        if !self.finishing() {
            self.begin_finish(doc);
            self.finishing = true;
        }
    }

    /// Takes the parser of `doc` from [`begin`].
    pub(crate) fn go_on_with(&mut self, paused: Option<Box<Paused>>, doc: &Document) {
        if let Some(Paused {
            at: At::Script(node, at),
            ..
        }) = paused.as_deref()
        {
            // As the parser made it, whatever other documents do to it before it runs.
            self.note_parsed(doc, *node, *at);
        }
        self.paused = paused;
    }

    /// The rest of the parse of a page whose load was stopped: there is none.
    pub(crate) fn abandon_parse(&mut self, doc: &mut Document) {
        if let Some(paused) = self.paused.take() {
            self.written = None;
            paused.parser.borrow_mut().release(doc);
            self.parse_ended(doc, &paused.parser);
        }
    }

    fn parse_ended(&mut self, doc: &mut Document, parser: &RefCell<lode_html::Parser>) {
        crate::details::ensure_exclusivity(doc);
        self.late_errors = Some(parser.borrow_mut().take_errors().len());
        self.begin_finish(doc);
        self.finishing = true;
    }
}
