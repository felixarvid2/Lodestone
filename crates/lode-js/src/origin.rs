//! Which script a function's code came from.
//!
//! Errors of a callback (a listener, an event handler, a timer, an animation frame callback, a
//! promise reaction, a `queueMicrotask` or `MutationObserver` callback) are reported under the
//! origin of the callback's **code**, not of the script that registered it: a function a muted
//! script (cross-origin, loaded without CORS) created stays muted when page script registers it,
//! and a page function stays the page's when a muted script registers it.
//!
//! Every classic script and module the host evaluates under a known [`ScriptLocation`] is parsed
//! with a Boa source path that keys a per-context table of locations ([`Origins`]). Boa copies a
//! script's path into the code block of every function compiled from it, so [`code_of`] finds
//! the location of any ordinary function from its code block alone, without running script.
//!
//! Boa prints the path in error text and in the page-visible `stack`, so the path is what script
//! sees as a frame's file:
//!
//! - A script that is not muted has its URL as its path (an inline script the document's URL; a
//!   module its own URL, also when it is imported, see [`module_path`]): its frames show that
//!   URL with their line and column, as in a browser. Nothing rewrites text to get there, so no
//!   function name or `//# sourceURL=` comment (Boa ignores those) can make a frame show another
//!   script's URL. An empty URL, one longer than [`MAX_SHOWN_URL`] bytes, one with control
//!   characters or one with `lodestone:` anywhere in it gets an opaque
//!   `lodestone:script:<n>` path instead, shown as Boa's `unknown at ` ([`clean`]).
//! - Every muted script, whatever its URL, has the one path [`MUTED_PATH`] and one table entry:
//!   a per-URL path or index would tell the page which URL a cross-origin load ended at (its
//!   final URL after redirects), or whether two loads ended at the same URL. [`clean`] shows
//!   its frames as `(cross-origin script)`, without line or column: positions in a script the
//!   page cannot read would tell it about that script's text (the length of personal data in
//!   it, say). The function name stays, as do the frames of built-ins it calls (`map
//!   (native)`), as in browsers; `Function.prototype.toString` of any muted function the page
//!   holds gives its whole source anyway.
//!
//! The `stack` getter ([`shown_path`]) and all host-facing error text
//! apply [`clean`]. Its patterns only ever drop a muted position or an index: a name that
//! contains them loses that part of its own text, and nothing maps to a URL.
//!
//! Not every callable has such a path:
//!
//! - A bound function is followed to its target (at most [`MAX_UNWRAP`] times).
//! - A native function has no code of its own: it takes the registration's origin, as before.
//! - Code that `eval` or the `Function` constructors compiled has no path that leads back to
//!   its creator (Boa gives it `eval at ` or none, and shows it so in `stack`). Its origin is the
//!   registration's, unless a caller that was not attributed page script ever compiled a string
//!   in this context ([`note_compile`]): from then on such code could be a muted script's, so it
//!   is muted unless the registration is muted already.
//! - A `Proxy` (Boa keeps its target and handler private, and its traps may be anyone's), the
//!   host's base frame and any other callable are opaque: the registration's origin, but muted
//!   once a muted script has run in this context.
//!
//! The host's own frame (`lodestone:base-frame`) is never in the table, so it never counts as a
//! page or muted origin.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use boa_engine::job::JobCallback;
use boa_engine::native_function::NativeFunctionObject;
use boa_engine::vm::SourcePath;
use boa_engine::{Context, JsObject};

use crate::event_loop::{CurrentLocation, ScriptLocation};

/// The source path prefix of attributed scripts whose URL is not shown (see the module docs).
const PREFIX: &str = "lodestone:script:";
/// The source path of every muted script.
pub(crate) const MUTED_PATH: &str = "lodestone:muted";
/// What error text and `stack` show in place of a muted script's path and position.
pub(crate) const MUTED_SHOWN: &str = "cross-origin script";
/// Longest URL used as a source path; a longer one gets an opaque path.
pub(crate) const MAX_SHOWN_URL: usize = 2048;
/// Most distinct locations a context attributes; later scripts run without a path (their
/// functions are then dynamic code, see the module docs).
const MAX_LOCATIONS: usize = 4096;
/// Most bound functions followed to their target.
pub(crate) const MAX_UNWRAP: usize = 64;

/// The table of script locations of a context, and what has run in it.
#[derive(Default)]
pub(crate) struct Origins {
    locations: RefCell<Vec<ScriptLocation>>,
    /// The source path of each location in the table.
    index: RefCell<HashMap<ScriptLocation, Rc<str>>>,
    /// The table entry of each source path.
    paths: RefCell<HashMap<Rc<str>, usize>>,
    /// The code of attributed scripts that was asked for last.
    recent: RefCell<[Option<Known>; RECENT]>,
    /// The entry of `recent` that goes next.
    oldest: Cell<usize>,
    /// A muted script has run in this context.
    muted_ran: Cell<bool>,
    /// Code that may not be the page's own compiled a string (`eval`, `Function`).
    dynamic_tainted: Cell<bool>,
}

/// How many files [`Origins`] knows without looking at their names: a page's promise reactions
/// come from few scripts at a time.
const RECENT: usize = 4;

/// An attributed script by the name its code shares. An entry of the table never changes, so this
/// holds for as long as the context does.
struct Known {
    file: Rc<str>,
    location: Rc<Registered>,
}

/// The registration location of a promise reaction (HTML's incumbent settings, as far as errors
/// go), see [`registration`].
pub(crate) struct Registered(Option<ScriptLocation>);

/// What kind of code a callable runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Code {
    /// Code of an attributed script.
    Script(ScriptLocation),
    /// A native function.
    Native,
    /// Code from `eval` or a `Function` constructor, or from a script parsed without a path.
    Dynamic,
    /// A proxy, the base frame, or anything else whose code cannot be told.
    Opaque,
}

impl Origins {
    /// The source path of a script evaluated under `location`; `None` once the table is full.
    fn path_for(&self, location: &ScriptLocation) -> Option<PathBuf> {
        // Every muted script shares one entry and one path, whatever its URL: the path is
        // visible in the page's `stack`, so a per-URL one would tell the page which URL a
        // cross-origin load ended at (its final URL after redirects). A muted location's URL is
        // never reported.
        let canonical;
        let location = if location.muted {
            self.muted_ran.set(true);
            canonical = muted();
            &canonical
        } else {
            location
        };
        if let Some(path) = self.index.borrow().get(location) {
            return Some(PathBuf::from(&**path));
        }
        let mut locations = self.locations.borrow_mut();
        if locations.len() >= MAX_LOCATIONS {
            // The script's functions will look like dynamic code: if it is muted, such code can
            // no longer be told apart from a muted script's.
            if location.muted {
                self.dynamic_tainted.set(true);
            }
            return None;
        }
        let i = locations.len();
        let path: Rc<str> = if location.muted {
            Rc::from(MUTED_PATH)
        } else if shown(&location.filename) {
            location.filename.clone()
        } else {
            Rc::from(format!("{PREFIX}{i}"))
        };
        locations.push(location.clone());
        self.index
            .borrow_mut()
            .insert(location.clone(), path.clone());
        self.paths.borrow_mut().insert(path.clone(), i);
        Some(PathBuf::from(&*path))
    }

    fn lookup(&self, path: &SourcePath) -> Code {
        match path {
            SourcePath::Path(p) => p
                .to_str()
                .and_then(|p| self.script(p))
                .map_or(Code::Opaque, Code::Script),
            SourcePath::None | SourcePath::Eval | SourcePath::Json => Code::Dynamic,
        }
    }

    /// The location of the attributed script with the source path `path`. By the exact string:
    /// `Path` equality compares components (`a//b` equals `a/b`).
    fn script(&self, path: &str) -> Option<ScriptLocation> {
        let i = *self.paths.borrow().get(path)?;
        self.locations.borrow().get(i).cloned()
    }

    /// The same for the name `file` that a script's code shares, as a registration under it.
    fn known(&self, file: &Rc<str>) -> Option<Rc<Registered>> {
        let mut recent = self.recent.borrow_mut();
        let found = recent.iter().flatten().find(|k| Rc::ptr_eq(&k.file, file));
        if let Some(known) = found {
            return Some(known.location.clone());
        }
        let location = Rc::new(Registered(Some(self.script(file)?)));
        let at = self.oldest.get();
        self.oldest.set((at + 1) % RECENT);
        recent[at] = Some(Known {
            file: file.clone(),
            location: location.clone(),
        });
        Some(location)
    }
}

/// Whether a script's URL can be its source path: not empty, not too long, no control
/// characters (they would break the lines of a `stack`), and nothing of the host's own
/// `lodestone:` names (the base frame, [`MUTED_PATH`], the opaque paths) anywhere in it, which
/// [`clean`] and the base frame's filters would take for their own.
fn shown(url: &str) -> bool {
    !url.is_empty()
        && url.len() <= MAX_SHOWN_URL
        && !url.chars().any(char::is_control)
        && !url.contains("lodestone:")
}

/// The source path that [`script_path`] and [`module_path`] are going to give the script from
/// `url`, if it does not depend on the scripts before it.
pub(crate) fn expected_path(url: &str, muted: bool) -> Option<&str> {
    if muted {
        Some(MUTED_PATH)
    } else {
        shown(url).then_some(url)
    }
}

/// Installs the table (once per context).
pub(crate) fn install(ctx: &mut Context) {
    if ctx.get_data::<Rc<Origins>>().is_none() {
        ctx.insert_data(Rc::new(Origins::default()));
    }
}

fn origins(ctx: &Context) -> Option<Rc<Origins>> {
    ctx.get_data::<Rc<Origins>>().cloned()
}

/// The location in effect (the event loop's), if any.
pub(crate) fn current(ctx: &Context) -> Option<ScriptLocation> {
    ctx.get_data::<CurrentLocation>()
        .and_then(|c| c.0.try_borrow().ok().and_then(|l| l.clone()))
}

/// Replaces the location in effect; returns the previous one.
pub(crate) fn set_current(
    ctx: &Context,
    location: Option<ScriptLocation>,
) -> Option<ScriptLocation> {
    ctx.get_data::<CurrentLocation>()
        .and_then(|c| {
            c.0.try_borrow_mut()
                .ok()
                .map(|mut l| std::mem::replace(&mut *l, location))
        })
        .flatten()
}

/// The source path for a script evaluated now: from the location in effect, `None` without one.
pub(crate) fn script_path(ctx: &Context) -> Option<PathBuf> {
    let location = current(ctx)?;
    origins(ctx)?.path_for(&location)
}

/// The source path for the code of an event handler content attribute whose value has the
/// origin `location`: none for a muted one (it is not given a position at all, and asking
/// would mark a muted script as having run).
pub(crate) fn handler_path(ctx: &Context, location: &ScriptLocation) -> Option<PathBuf> {
    if location.muted {
        return None;
    }
    origins(ctx)?.path_for(location)
}

/// The source path for a module whose own URL (its `import.meta.url`) is `url`, parsed now:
/// the muted path while a muted script's location is in effect (as for a classic script), else
/// the module's URL, not muted. A module's source is fetched with CORS (or is inline in, or a
/// `blob:` of, the document), so the page may read it: its code is not a muted script's even
/// when no location is in effect, as while the imports of a graph load in promise jobs.
pub(crate) fn module_path(ctx: &Context, url: &str) -> Option<PathBuf> {
    let location = match current(ctx) {
        Some(l) if l.muted => l,
        _ => ScriptLocation {
            filename: Rc::from(url),
            muted: false,
        },
    };
    origins(ctx)?.path_for(&location)
}

/// What code `f` runs (see the module docs). Reads internal slots only: no script runs.
pub(crate) fn code_of(ctx: &mut Context, f: &JsObject) -> Code {
    let mut f = f.clone();
    let mut bound = false;
    for _ in 0..=MAX_UNWRAP {
        if let Some(target) = f.bound_target(ctx) {
            f = target;
            bound = true;
            continue;
        }
        if let Some(path) = f.code_path(ctx) {
            return origins(ctx).map_or(Code::Opaque, |table| table.lookup(&path));
        }
        if f.is::<NativeFunctionObject>() {
            // A bound native calls what it was bound to (`Function.prototype.call.bind(f)`),
            // whoever's that is.
            return if bound { Code::Opaque } else { Code::Native };
        }
        return Code::Opaque;
    }
    Code::Opaque
}

/// The code of the innermost running frame, `None` when no script frame runs (the base frame
/// alone, or nothing).
pub(crate) fn caller(ctx: &mut Context) -> Option<Code> {
    let frame = ctx.stack_trace().next()?;
    let path = &frame.position().path;
    Some(origins(ctx)?.lookup(path))
}

/// Whether every script frame on the stack is the page's: each frame's code resolves (see
/// [`resolve_code`], with the location in effect standing in) to an unmuted location. Code that
/// may be a muted script's (muted script code, `eval` or `Function` code once a muted script may
/// have made it, opaque code once a muted script ran) or of unknown origin anywhere on the stack
/// makes this false.
pub(crate) fn stack_is_page(ctx: &mut Context) -> bool {
    let current = current(ctx);
    if !current.as_ref().is_some_and(|l| !l.muted) {
        return false;
    }
    let frames: Vec<_> = ctx.stack_trace().collect();
    let Some(table) = origins(ctx) else {
        return false;
    };
    frames.iter().all(|frame| {
        let path = &frame.position().path;
        resolve_code(ctx, table.lookup(path), current.clone()).is_some_and(|l| !l.muted)
    })
}

/// The location in effect when every frame on the stack is the page's ([`stack_is_page`]);
/// otherwise muted, or unknown when no location is in effect. For callbacks the host's own JS
/// registers on behalf of whatever script called it.
pub(crate) fn stack_location(ctx: &mut Context) -> Option<ScriptLocation> {
    let current = current(ctx)?;
    if stack_is_page(ctx) {
        Some(current)
    } else {
        Some(muted())
    }
}

/// A muted location (`Script error.` for the page and the host).
fn muted() -> ScriptLocation {
    ScriptLocation {
        filename: Rc::from(""),
        muted: true,
    }
}

/// The location errors of `code` are reported under, `registered` being the location in effect
/// when it was registered.
pub(crate) fn resolve_code(
    ctx: &Context,
    code: Code,
    registered: Option<ScriptLocation>,
) -> Option<ScriptLocation> {
    let table = origins(ctx);
    let suspect = match code {
        Code::Script(l) => return Some(l),
        Code::Native => return registered,
        Code::Dynamic => table.is_none_or(|t| t.dynamic_tainted.get()),
        Code::Opaque => table.is_none_or(|t| t.muted_ran.get()),
    };
    if suspect && !registered.as_ref().is_some_and(|l| l.muted) {
        return Some(muted());
    }
    registered
}

/// The location errors of calling `f` are reported under (see [`resolve_code`]).
pub(crate) fn resolve(
    ctx: &mut Context,
    f: &JsObject,
    registered: Option<ScriptLocation>,
) -> Option<ScriptLocation> {
    let code = code_of(ctx, f);
    resolve_code(ctx, code, registered)
}

/// The registration location of a callback registered now: the location of the calling frame's
/// code when it is an attributed script. When it is not (the host's own JS, `eval` or `Function`
/// code, which may run on behalf of any script), only a muted location in effect is kept, else
/// the origin is unknown. With no script frame, the location in effect. Used for promise
/// reactions and `queueMicrotask`, whose native callbacks (the continuation of an `await`) have
/// no code of their own.
pub(crate) fn registration(ctx: &mut Context) -> Option<ScriptLocation> {
    match caller(ctx) {
        Some(Code::Script(l)) => Some(l),
        Some(_) => current(ctx).filter(|l| l.muted),
        None => current(ctx),
    }
}

/// [`registration`] for a promise reaction, to be kept with it.
pub(crate) fn reaction_registration(ctx: &mut Context) -> Rc<Registered> {
    if let Some(file) = ctx.running_file()
        && let Some(known) = ctx
            .get_data::<Rc<Origins>>()
            .and_then(|table| table.known(&file))
    {
        return known;
    }
    Rc::new(Registered(registration(ctx)))
}

/// Puts the location of `callback`, a promise reaction kept with `registered`, in effect: what
/// [`resolve`] finds for it.
pub(crate) fn enter_reaction(ctx: &mut Context, callback: &JobCallback, registered: &dyn Any) {
    let location = if let Some(file) = callback.file(ctx)
        && let Some(known) = ctx
            .get_data::<Rc<Origins>>()
            .and_then(|table| table.known(&file))
    {
        known.0.clone()
    } else {
        let registered = registered.downcast_ref::<Registered>();
        let registered = registered.and_then(|r| r.0.clone());
        resolve(ctx, &callback.callback(ctx), registered)
    };
    set_current(ctx, location);
}

/// `eval` or a `Function` constructor compiles a string now. Unless the caller is attributed
/// page script, or dynamic code made while nothing else had compiled strings and while a page
/// location is in effect, code made from strings can no longer be told apart from a muted
/// script's. A muted location in effect always counts (a native the muted script registered,
/// such as `Function` itself, has no frame of its own).
pub(crate) fn note_compile(ctx: &mut Context) {
    let current = current(ctx);
    let caller = caller(ctx);
    let Some(table) = origins(ctx) else { return };
    let page = !current.as_ref().is_some_and(|l| l.muted)
        && match caller {
            Some(Code::Script(l)) => !l.muted,
            Some(Code::Dynamic) => current.is_some() && !table.dynamic_tainted.get(),
            Some(Code::Native | Code::Opaque) | None => false,
        };
    if !page {
        table.dynamic_tainted.set(true);
    }
}

/// How `stack` shows the source path `path` ([`clean`] does the same to a whole text).
pub(crate) fn shown_path(path: &str) -> Option<(String, bool)> {
    if path == MUTED_PATH {
        return Some((MUTED_SHOWN.to_owned(), false));
    }
    path.starts_with(PREFIX)
        .then(|| ("unknown at ".to_owned(), true))
}

/// Error text as page script (`stack`) and the host see it: Boa's `unknown at ` in place of the
/// opaque `lodestone:script:<n>` paths, and [`MUTED_SHOWN`] in place of the muted path with its
/// line and column. Paths that are URLs stay as they are.
pub(crate) fn clean(text: String) -> String {
    if !text.contains(PREFIX) && !text.contains(MUTED_PATH) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    loop {
        let script = rest.find(PREFIX);
        let muted = rest.find(MUTED_PATH);
        let (at, is_muted) = match (script, muted) {
            (Some(s), Some(m)) if m < s => (m, true),
            (Some(s), _) => (s, false),
            (None, Some(m)) => (m, true),
            (None, None) => break,
        };
        out.push_str(&rest[..at]);
        if is_muted {
            let tail = &rest[at + MUTED_PATH.len()..];
            out.push_str(MUTED_SHOWN);
            rest = &tail[position_len(tail)..];
        } else {
            let tail = &rest[at + PREFIX.len()..];
            let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
            out.push_str(if digits == 0 { PREFIX } else { "unknown at " });
            rest = &tail[digits..];
        }
    }
    out.push_str(rest);
    out
}

/// The length of a `:<line>:<column>` suffix at the start of `s` as Boa writes it (numbers, or
/// `?` when unknown), 0 when there is none.
fn position_len(s: &str) -> usize {
    let part = |s: &str| {
        let s = s.strip_prefix(':')?;
        let n = if s.starts_with('?') {
            1
        } else {
            s.bytes().take_while(u8::is_ascii_digit).count()
        };
        (n > 0).then_some(1 + n)
    };
    part(s)
        .and_then(|a| part(&s[a..]).map(|b| a + b))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::Path;
    use std::rc::Rc;

    use boa_engine::{JsObject, Script, Source};

    use super::{
        Code, MAX_SHOWN_URL, MUTED_PATH, PREFIX, clean, code_of, origins, resolve_code, script_path,
    };
    use crate::event_loop::{CurrentLocation, ScriptLocation};
    use crate::{JsContext, Limits};

    fn function(c: &mut JsContext, path: Option<&Path>) -> JsObject {
        let src = Source::from_bytes("(function () { return 1; })");
        let script = match path {
            Some(p) => Script::parse(src.with_path(p), None, &mut c.ctx),
            None => Script::parse(src, None, &mut c.ctx),
        };
        script
            .unwrap()
            .evaluate(&mut c.ctx)
            .unwrap()
            .as_object()
            .unwrap()
            .clone()
    }

    fn location(filename: &str, muted: bool) -> ScriptLocation {
        ScriptLocation {
            filename: Rc::from(filename),
            muted,
        }
    }

    #[test]
    fn code_takes_the_origin_of_its_script() {
        let mut c = JsContext::new(Limits::default());
        let cell = Rc::new(RefCell::new(Some(location("https://a.test/", false))));
        c.ctx.insert_data(CurrentLocation(cell.clone()));
        let page_path = script_path(&c.ctx).unwrap();
        let page = function(&mut c, Some(&page_path));
        assert_eq!(
            code_of(&mut c.ctx, &page),
            Code::Script(location("https://a.test/", false))
        );
        // A path that looks like ours but names no entry is opaque too.
        let forged = function(&mut c, Some(Path::new("lodestone:script:999")));
        assert_eq!(code_of(&mut c.ctx, &forged), Code::Opaque);
        let dynamic = function(&mut c, None);
        assert_eq!(code_of(&mut c.ctx, &dynamic), Code::Dynamic);
        // Opaque code takes the registration until a muted script ran, then it is muted.
        let page_loc = Some(location("https://a.test/", false));
        assert_eq!(
            resolve_code(&c.ctx, Code::Opaque, page_loc.clone()),
            page_loc
        );
        *cell.borrow_mut() = Some(location("https://b.test/x.js", true));
        let muted_path = script_path(&c.ctx).unwrap();
        assert_ne!(muted_path, page_path);
        assert!(origins(&c.ctx).unwrap().muted_ran.get());
        let resolved = resolve_code(&c.ctx, Code::Opaque, page_loc).unwrap();
        assert!(resolved.muted && resolved.filename.is_empty());
        assert_eq!(
            resolve_code(&c.ctx, Code::Opaque, None).map(|l| l.muted),
            Some(true)
        );
    }

    #[test]
    fn a_muted_script_past_the_table_cap_taints_dynamic_code() {
        let mut c = JsContext::new(Limits::default());
        let cell = Rc::new(RefCell::new(None));
        c.ctx.insert_data(CurrentLocation(cell.clone()));
        for i in 0..super::MAX_LOCATIONS {
            *cell.borrow_mut() = Some(location(&format!("https://a.test/{i}.js"), false));
            assert!(script_path(&c.ctx).is_some());
        }
        let page = Some(location("https://a.test/0.js", false));
        assert_eq!(resolve_code(&c.ctx, Code::Dynamic, page.clone()), page);
        *cell.borrow_mut() = Some(location("https://b.test/x.js", true));
        assert_eq!(script_path(&c.ctx), None);
        let resolved = resolve_code(&c.ctx, Code::Dynamic, page).unwrap();
        assert!(resolved.muted);
    }

    #[test]
    fn scripts_have_their_url_as_path_unless_muted_or_unsuitable() {
        let mut c = JsContext::new(Limits::default());
        let cell = Rc::new(RefCell::new(None));
        c.ctx.insert_data(CurrentLocation(cell.clone()));
        let mut path_of = |filename: &str, muted: bool| {
            *cell.borrow_mut() = Some(location(filename, muted));
            let path = script_path(&c.ctx).unwrap();
            let f = function(&mut c, Some(&path));
            let code = code_of(&mut c.ctx, &f);
            (path.to_str().unwrap().to_owned(), code)
        };
        let (page, code) = path_of("https://a.test/x.js", false);
        assert_eq!(page, "https://a.test/x.js");
        assert_eq!(code, Code::Script(location("https://a.test/x.js", false)));
        // Compared as strings: `Path` would take `//` for `/`.
        let (doubled, code) = path_of("https://a.test//x.js", false);
        assert_eq!(doubled, "https://a.test//x.js");
        assert_eq!(code, Code::Script(location("https://a.test//x.js", false)));
        // Every muted script has the one muted path, whatever its URL.
        let (a, code) = path_of("https://b.test/a.js", true);
        let (b, _) = path_of("https://a.test/x.js", true);
        assert_eq!((a.as_str(), b.as_str()), (MUTED_PATH, MUTED_PATH));
        assert_eq!(code, Code::Script(location("", true)));
        // No URL, one with the host's names in it, a long one or one with a line break: opaque.
        let long = format!("https://a.test/{}", "x".repeat(MAX_SHOWN_URL));
        for odd in [
            "",
            MUTED_PATH,
            "lodestone:script:0",
            "https://a.test/lodestone:muted:1:2",
            "https://a.test/x(lodestone:base-frame:1:1)",
            &long,
        ] {
            let (path, code) = path_of(odd, false);
            assert!(path.starts_with(PREFIX), "{odd}: {path}");
            assert_eq!(code, Code::Script(location(odd, false)), "{odd}");
        }
        let (path, _) = path_of("https://a.test/\nx", false);
        assert!(path.starts_with(PREFIX), "{path}");
    }

    #[test]
    fn clean_restores_unknown_positions_and_hides_muted_ones() {
        assert_eq!(
            clean("Error: x (lodestone:script:12:1:5)\n    at f (lodestone:script:0:3:4)".into()),
            "Error: x (unknown at :1:5)\n    at f (unknown at :3:4)"
        );
        assert_eq!(clean("lodestone:script:x".into()), "lodestone:script:x");
        assert_eq!(
            clean(
                "Error: x (lodestone:muted:1:5)\n    at f (lodestone:muted:?:?)\n    \
                 at g (https://a.test/x.js:3:4)\n    at h (lodestone:muted)"
                    .into()
            ),
            "Error: x (cross-origin script)\n    at f (cross-origin script)\n    \
             at g (https://a.test/x.js:3:4)\n    at h (cross-origin script)"
        );
        // A partial position goes with the path; what follows stays.
        assert_eq!(
            clean("lodestone:muted:12:x lodestone:muted::".into()),
            "cross-origin script:12:x cross-origin script::"
        );
        assert_eq!(
            clean("https://a.test/x.js:1:2".into()),
            "https://a.test/x.js:1:2"
        );
    }
}
