//! Form submission, reset and `<label>` activation (form controls part 3; HTML §4.10.21).
//!
//! **Triggers.** A submit button (`<button>` without `type`, with `type=submit` or with an
//! invalid `type`; `<input type=submit>`) submits its form when it is clicked (press and release
//! on it, or on something inside a `<button>`), or when Enter or Space is pressed while it has
//! focus. A disabled button does nothing. Enter in a one-line field, a checkbox or a radio
//! button is *implicit submission* (§4.10.21.2): the form's default button (its first submit
//! button in tree order) is activated, and a disabled default button means nothing happens; a
//! form without a submit button is submitted only when it has at most one field that blocks
//! implicit submission (an `input` that is a one-line text field, which here is every `type`
//! that is not a checkbox, radio, button, submit, reset or hidden). `<input type=image>` is not
//! an image button: it is a text field here. `type=file` is in the entry list of a
//! `multipart/form-data` submission only (see below); the text encodings leave it out.
//!
//! **Form owner and the form data set.** The owner of a control is the `form` element its `form`
//! attribute names (none if there is no such form), else its nearest `<form>` ancestor; the DOM
//! does not record the parser's form pointer, and the parser never nests forms (see
//! `lode_dom::forms::form_owner`). The entry list is built by `lode_dom::forms::entry_list`
//! from the current form state (what was typed or toggled), in tree order: successful controls
//! only (enabled, named, checked or selected where that applies, only the submitter among the
//! buttons), newlines as CRLF, UTF-8. A `<select>` contributes one entry per selected, not
//! disabled option: every selected option of a `multiple` list box, the one selected option of
//! a single-selection list box (none when it has no selection, since a list box has no implicit
//! first selection), or the selected option of a drop-down. A named text field or `textarea`
//! with a non-empty `dirname` attribute contributes a following entry whose name is `dirname`
//! and whose value is `ltr` or `rtl` from the control's computed `direction` (HTML §4.10.19.2;
//! `dir` attributes and inherited CSS); it counts against the same entry and size caps. The
//! script-planned submissions (and `FormData`) read direction from `dir` attributes, since
//! they run without the view's styles.
//!
//! **Method, action, enctype.** `formaction`, `formmethod` and `formenctype` of the submitter
//! override the form's `action`, `method` and `enctype`. The method is `get` (default and for
//! every unknown value) or `post`; `dialog` is not supported (refused). The action is resolved
//! against the document base URL; an empty or missing action is the document URL. The target is
//! the submitter's `formtarget`, else the form's `target`, else the `target` of the document's
//! first `<base target>`: a submission whose target names an `<iframe name>` of the page
//! (`View::named_frame`; the keywords never do) loads in that frame, after the CSP `form-action`
//! check, through every check of a frame navigation (URL policy and mixed content, `frame-src`,
//! `X-Frame-Options`, the embedder's policy, the caps); see the `frames` module. A `POST` there
//! carries its body and the page's `Origin` through the frame loader once (see below). Every
//! other submission (`_self`, `_parent`, `_top`, `_blank`, an unknown name) navigates this view,
//! so a form never opens another view.
//!
//! **Forms in frame documents.** A submit button of a frame's document submits on a click
//! (press and release on it), on Enter or Space while it has focus, and Enter in a one-line
//! field, checkbox or radio button there is implicit submission (the same default-button rule);
//! a frame script's `form.submit()` and `requestSubmit()` are planned in the frame and carried
//! out at the next pump. Reset buttons, labels and toggles act in the owning frame.
//! For a submission, the
//! frame's sandbox must have `allow-forms` (else `FormSubmissionBlocked` with `Sandboxed`, and
//! no validation or `submit` event), static validation (an invalid form does not submit; no
//! `invalid` event, no message), the cancelable `submit` event in the frame's context (nothing
//! is submitted while the frame's scripts have not run yet), the plan from the frame's document,
//! base URL and Referrer Policy, then the frame's own CSP `form-action`. The target is resolved
//! by the frame link rules (`View::frame_destination`): the frame itself and its descendants,
//! by name a same-origin ancestor or a same-origin frame (a sandboxed frame only itself and its
//! descendants), the view only with `allow-top-navigation` (or `-by-user-activation` for a click
//! or key; a script's submission has no activation, so it reaches the view only with plain
//! `allow-top-navigation`, or from an unsandboxed frame same-origin with the page), and `_blank` only with `allow-popups` and
//! `allow-popups-to-escape-sandbox`, where it navigates the view under the `_top` rule. Anything
//! else does nothing. A blocked submission is reported with the page's `<iframe>` (the
//! outermost one on the way) as `form`. A `POST` sends the frame's `Origin` (`null` when
//! opaque), into a frame or to the view, and its redirects are checked against the frame's
//! `form-action`. Only `http`, `https`, `file` (when
//! enabled for the view) and `about:blank` are navigated to, and `blob:` by a `GET` into a
//! frame (the action URL as it is, no query; see the `frames` module); `javascript:` (never run),
//! `mailto:`, `data:` and any other scheme are refused with
//! [`ViewEvent::FormSubmissionBlocked`](crate::ViewEvent::FormSubmissionBlocked), and the page
//! stays.
//!
//! - **GET**: the query of the action URL is replaced by the `application/x-www-form-urlencoded`
//!   serialization (an empty list gives a trailing `?`, as the standard says), the fragment is
//!   kept, and the view navigates to the result with [`NavigationCause::FormSubmit`].
//! - **POST** (`http(s)` only): the body is the urlencoded serialization
//!   (`application/x-www-form-urlencoded`, the default), the `text/plain` encoding
//!   (`enctype=text/plain`) or `multipart/form-data`, sent with the matching `Content-Type`
//!   (with its `boundary` for multipart); the navigation carries an `Origin` header (`null` for
//!   `load_html` documents). The body is at most [`lode_net::limits::MAX_REQUEST_BODY_BYTES`]
//!   (16 MiB) and at most 10 000 controls are submitted; larger forms are refused. A `GET` query
//!   is capped by the same byte limit.
//! - **Multipart** (HTML §4.10.21.8): the entry list keeps the `input type=file` controls in tree
//!   order. A control contributes one file part per selected file (name, type and bytes), or,
//!   without a selection, one empty part with `filename=""` and `application/octet-stream`.
//!   Selections exist only in the page's script realm (the host picker or a drop put them
//!   there); `View::submit_form` and script submissions read them through
//!   `lode_js::dom::fetch::FormFiles`, which uses private state only and never the filesystem.
//!   Without scripting every file control is empty; a selection that can no longer be read
//!   (scripting ended for the page) refuses the submission. A `formdata` listener's `File` values are
//!   sent as file parts. The body is encoded by `lode_js::dom::fetch::encode_form_data`, the
//!   script Fetch encoder: `"`, CR and LF in names and file names become `%22`, `%0D`, `%0A`
//!   (after names' newlines become CRLF), the boundary is random, and at most 1,024 parts and
//!   16 MiB of encoded body are allowed (refused with `TooManyEntries` / `TooLarge` before
//!   anything is sent). Files are read under the same budget, so reading stops early.
//! - **Redirects** after a `POST`: 301 and 302 become `GET`, 303 becomes `GET`, 307 and 308 keep
//!   `POST` and the body (the redirect driver of `lode-net`); the body is dropped with the method.
//! - **Into a frame**: the body rides on the frame's navigation and is taken out when the load
//!   starts, so any later load of that frame is a `GET`; every redirect hop is checked against
//!   the submitter's `form-action` too.
//! - **History**: the body is never stored. The committed history entry holds the final URL, so
//!   reload, back and forward re-request it with `GET` and **never re-submit** the form. (After
//!   a `POST` that was not redirected this fetches the action URL with `GET`, which a server may
//!   answer differently; there is no "confirm form resubmission" prompt.)
//!
//! **Reset.** `<input type=reset>` and `<button type=reset>` clear the user state (typed text,
//! toggles, chosen options) of every control of the form, so the content attributes show again.
//!
//! **`<label>`.** A click (press and release) on a `<label>`, or inside it on something that is
//! not itself a control or link, activates its labeled control: the element with the id of
//! `for` if that is labelable (`input` that is not hidden, `button`, `select`, `textarea`), else,
//! without `for`, the first labelable descendant. A checkbox toggles and a radio is checked, a
//! text field, `select` or `textarea` takes focus, a button is clicked (a submit button
//! submits). A disabled control does nothing. Not done: `output`, `meter`, `progress` as
//! labeled elements; `<input type=image>` coordinates; file names of file controls in
//! the urlencoded and `text/plain` encodings (left out there); charsets other than UTF-8 in
//! `multipart/form-data`.

use lode_dom::forms::{self as f, FormEnctype, FormMethod};
use lode_dom::{Document, FocusBy, NodeId};
use lode_js::dom::fetch::{FormFiles, FormFilesError, FormPart, MAX_FORM_PARTS, encode_form_data};
use lode_net::form;
use lode_net::limits::MAX_REQUEST_BODY_BYTES;
use std::sync::Arc;

use crate::{HistoryEntry, NavTarget, NavigationCause, NodeHandle, Source, Url, View, ViewEvent};

/// The body of a form submission `POST`, carried by a not yet committed history entry.
#[derive(Clone, Debug)]
pub(crate) struct Submission {
    pub body: Vec<u8>,
    /// With the random `boundary` parameter for `multipart/form-data`.
    pub content_type: String,
}

/// Why a form submission was refused (see [`ViewEvent::FormSubmissionBlocked`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SubmissionBlocked {
    /// The action is not a URL.
    InvalidAction,
    /// A Content Security Policy disallows the action.
    ContentSecurityPolicy,
    /// The action's scheme is not navigated to (`javascript:`, `mailto:`, `data:`, ...).
    UnsupportedScheme(String),
    /// A `POST` to something other than `http(s)`.
    PostScheme(String),
    /// `method=dialog`.
    DialogMethod,
    /// The encoded form (for `multipart/form-data`: with its files and framing) is larger than
    /// `limit` bytes.
    TooLarge { limit: usize },
    /// More controls than are submitted (for `multipart/form-data`: more than
    /// [`MAX_FORM_PARTS`](lode_js::dom::fetch::MAX_FORM_PARTS) parts, one per file).
    TooManyEntries,
    /// A file control of a `multipart/form-data` submission has a selection whose files can no
    /// longer be read (scripting ended for the page). Refused rather than sent without them.
    FilesUnavailable,
    /// The form is in a sandboxed frame document without `allow-forms`.
    Sandboxed,
}

impl std::fmt::Display for SubmissionBlocked {
    fn fmt(&self, fm: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SubmissionBlocked::ContentSecurityPolicy => {
                fm.write_str("content security policy disallows the form action")
            }
            SubmissionBlocked::InvalidAction => fm.write_str("the form action is not a valid URL"),
            SubmissionBlocked::UnsupportedScheme(s) => {
                write!(fm, "forms cannot be submitted to {s}: URLs")
            }
            SubmissionBlocked::PostScheme(s) => {
                write!(fm, "a POST to {s}: is not allowed (http and https only)")
            }
            SubmissionBlocked::DialogMethod => {
                fm.write_str("method=dialog submission is not supported")
            }
            SubmissionBlocked::TooLarge { limit } => {
                write!(fm, "the form data is larger than {limit} bytes")
            }
            SubmissionBlocked::TooManyEntries => {
                fm.write_str("the form has too many controls to submit")
            }
            SubmissionBlocked::FilesUnavailable => {
                fm.write_str("the files selected in the form are no longer available")
            }
            SubmissionBlocked::Sandboxed => {
                fm.write_str("the form is in a sandboxed frame without allow-forms")
            }
        }
    }
}

impl std::error::Error for SubmissionBlocked {}

/// What activating a button does.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    Submit,
    Reset,
    /// `type=button`: nothing (no scripts).
    Plain,
}

/// The kind of `node` if it is a `<button>` or an `<input>` push button.
pub(crate) fn button_kind(doc: &Document, node: NodeId) -> Option<ButtonKind> {
    let d = doc.element(node)?;
    if d.namespace != lode_dom::Namespace::Html {
        return None;
    }
    match d.name.as_str() {
        "button" => {
            let t = d.attr("type").map(str::trim).unwrap_or("");
            Some(if d.attr("commandfor").is_some() {
                ButtonKind::Plain
            } else if t.eq_ignore_ascii_case("reset") {
                ButtonKind::Reset
            } else if t.eq_ignore_ascii_case("button") {
                ButtonKind::Plain
            } else {
                ButtonKind::Submit
            })
        }
        "input" => match f::input_type(d)? {
            f::InputType::Submit | f::InputType::Image => Some(ButtonKind::Submit),
            f::InputType::Reset => Some(ButtonKind::Reset),
            f::InputType::Button => Some(ButtonKind::Plain),
            _ => None,
        },
        _ => None,
    }
}

/// Elements a `<label>` can label (HTML §4.10.2, the subset that exists here).
fn labelable(doc: &Document, node: NodeId) -> bool {
    let Some(d) = doc.element(node) else {
        return false;
    };
    if d.namespace != lode_dom::Namespace::Html {
        return false;
    }
    match d.name.as_str() {
        "button" | "select" | "textarea" => true,
        "input" => f::input_type(d) != Some(f::InputType::Hidden),
        _ => false,
    }
}

/// The control `label` labels, if any.
pub(crate) fn labeled_control(doc: &Document, label: NodeId) -> Option<NodeId> {
    let d = doc.element(label)?;
    if let Some(id) = d.attr("for") {
        return f::find_by_id(doc, label, id).filter(|&n| labelable(doc, n));
    }
    doc.descendants(label)
        .take(f::MAX_SCAN_NODES)
        .find(|&n| n != label && labelable(doc, n))
}

/// What a submission does, decided from the document; the view then navigates or reports.
pub(crate) enum Plan {
    /// The entry to navigate to and the submission's target (the submitter's `formtarget`,
    /// else the form's `target`), trimmed.
    Navigate(Box<HistoryEntry>, Option<String>),
    Blocked(SubmissionBlocked),
}

impl Plan {
    /// The name of the frame or view it navigates, if it has one.
    pub(crate) fn target(&self) -> Option<&str> {
        match self {
            Plan::Navigate(_, target) => target.as_deref(),
            Plan::Blocked(_) => None,
        }
    }
}

/// The files of a submission: read from the script realm for a `multipart/form-data` `POST`
/// (see [`lode_js::dom::fetch::FormFiles`]); empty without scripting, where no control can hold
/// a selection.
pub(crate) type Files = Result<FormFiles, FormFilesError>;

/// The direction a `dirname` entry submits for a control: its computed `direction` under the
/// document's styles (inherited from ancestors, set from `dir` attributes), or the `dir`
/// attributes when the node has no computed style.
pub(crate) fn control_direction<'a>(
    doc: &'a Document,
    styles: &'a lode_css::StyledDocument,
) -> impl Fn(NodeId) -> f::TextDirection + 'a {
    move |node| match styles.get(node).map(|s| s.direction) {
        Some(lode_css::Direction::Rtl) => f::TextDirection::Rtl,
        Some(lode_css::Direction::Ltr) => f::TextDirection::Ltr,
        None => f::html_direction(doc, node),
    }
}

// The multipart encoder (shared with script Fetch) and the navigation body cap are one limit.
const _: () = assert!(lode_js::dom::fetch::MAX_REQUEST_BODY_BYTES == MAX_REQUEST_BODY_BYTES);

/// Builds the plan for submitting `form` with `submitter`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    doc: &Document,
    document_url: &Url,
    referrer_url: &Url,
    base: &Url,
    form_node: NodeId,
    submitter: Option<NodeId>,
    edited: Option<Vec<(String, String)>>,
    files: Files,
    direction: &dyn Fn(NodeId) -> f::TextDirection,
    policy: lode_net::ReferrerPolicy,
) -> Plan {
    let attr = |n: NodeId, name: &str| doc.element(n).and_then(|e| e.attr(name));
    // The submitter's attributes win; only buttons are submitters.
    let over = |name: &str| submitter.and_then(|s| attr(s, name));
    let method = f::submission_method(doc, form_node, submitter);
    let enctype = f::submission_enctype(doc, form_node, submitter);
    let action = over("formaction")
        .or_else(|| attr(form_node, "action"))
        .map(|a| a.trim_matches(|c: char| c.is_ascii_whitespace()))
        .unwrap_or("");

    if method == FormMethod::Dialog {
        return Plan::Blocked(SubmissionBlocked::DialogMethod);
    }
    let mut url = if action.is_empty() {
        document_url.clone()
    } else {
        match crate::charset::join(base, action, doc) {
            Some(u) => u,
            None => return Plan::Blocked(SubmissionBlocked::InvalidAction),
        }
    };
    let scheme = url.scheme().to_owned();
    // A `blob:` action only navigates a frame (see `View::apply_form_plan`).
    let navigable = match scheme.as_str() {
        "http" | "https" | "file" | "blob" => true,
        "about" => url.path() == "blank",
        _ => false,
    };
    if !navigable {
        return Plan::Blocked(SubmissionBlocked::UnsupportedScheme(scheme));
    }
    if method == FormMethod::Post && !matches!(scheme.as_str(), "http" | "https") {
        return Plan::Blocked(SubmissionBlocked::PostScheme(scheme));
    }
    let too_large = SubmissionBlocked::TooLarge {
        limit: MAX_REQUEST_BODY_BYTES,
    };
    let list_error = |e: f::EntryListError| match e {
        f::EntryListError::TooManyEntries => SubmissionBlocked::TooManyEntries,
        _ => SubmissionBlocked::TooLarge {
            limit: MAX_REQUEST_BODY_BYTES,
        },
    };

    let charset = crate::charset::of_form(doc, form_node);
    let encode = crate::charset::encoder(charset);
    let encode_text = |text: &str| match &encode {
        Some(f) => f(text),
        None => text.as_bytes().to_vec(),
    };

    let mut entry;
    if method == FormMethod::Post && enctype == FormEnctype::Multipart {
        let body = match multipart(doc, form_node, submitter, edited, files, direction) {
            Ok(b) => b,
            Err(reason) => return Plan::Blocked(reason),
        };
        entry = HistoryEntry::new(url, Source::Url);
        entry.submission = Some(body);
    } else {
        let entries = match edited.map_or_else(
            || f::entry_list(doc, form_node, submitter, MAX_REQUEST_BODY_BYTES, direction),
            |entries| f::edited_entry_list(entries, MAX_REQUEST_BODY_BYTES),
        ) {
            Ok(e) => e,
            Err(e) => return Plan::Blocked(list_error(e)),
        };
        if method == FormMethod::Post {
            let (body, content_type) = if enctype == FormEnctype::TextPlain {
                (encode_text(&form::text_plain(&entries)), form::TEXT_PLAIN)
            } else {
                let body = form::urlencoded_in(&entries, encode.as_deref());
                (body.into_bytes(), form::URLENCODED)
            };
            if body.len() > MAX_REQUEST_BODY_BYTES {
                return Plan::Blocked(too_large);
            }
            entry = HistoryEntry::new(url, Source::Url);
            entry.submission = Some(Submission {
                body,
                content_type: content_type.to_owned(),
            });
        } else {
            let query = form::urlencoded_in(&entries, encode.as_deref());
            if query.len() > MAX_REQUEST_BODY_BYTES {
                return Plan::Blocked(too_large);
            }
            // A `blob:` action is navigated to as it is (HTML "get action URL", as for
            // `data:`): its store knows the URL without a query.
            if scheme != "blob" {
                url.set_query(Some(&query));
            }
            entry = HistoryEntry::new(url, Source::Url);
        }
    }
    entry.referrer = crate::referrer::navigation_referrer(doc, form_node, referrer_url, policy);
    let target = over("formtarget")
        .or_else(|| attr(form_node, "target"))
        .map(|t| t.trim_matches(|c: char| c.is_ascii_whitespace()).to_owned())
        .or_else(|| base_target(doc));
    Plan::Navigate(Box::new(entry), target)
}

/// The `target` of the document's first `<base>` element that has one, trimmed (HTML
/// "get an element's target"): the target of links and forms that have none of their own.
pub(crate) fn base_target(doc: &Document) -> Option<String> {
    let root = doc.document_element()?;
    doc.tree_descendants(root)
        .take(f::MAX_SCAN_NODES)
        .find_map(|n| {
            let e = doc.element(n)?;
            if e.namespace != lode_dom::Namespace::Html || e.name != "base" {
                return None;
            }
            e.attr("target")
        })
        .map(|t| t.trim_matches(|c: char| c.is_ascii_whitespace()).to_owned())
}

/// What implicit submission (Enter in the field `node`) submits: the form and its default
/// button, or no submitter for a form without one that has at most one field blocking implicit
/// submission. `None` when nothing is submitted (no form owner, a disabled default button,
/// several blocking fields).
pub(crate) fn implicit_submission(
    doc: &Document,
    node: NodeId,
) -> Option<(NodeId, Option<NodeId>)> {
    let form_node = f::form_owner(doc, node)?;
    let controls = f::form_controls(doc, form_node);
    let default = controls
        .iter()
        .copied()
        .find(|&c| button_kind(doc, c) == Some(ButtonKind::Submit));
    if let Some(b) = default {
        return (!f::is_disabled(doc, b)).then_some((form_node, Some(b)));
    }
    let blockers = controls
        .iter()
        .filter(|&&c| {
            doc.element(c)
                .and_then(f::input_type)
                .is_some_and(|t| t.is_text_field())
        })
        .count();
    (blockers <= 1).then_some((form_node, None))
}

/// Static validation of a frame document's form (HTML "statically validate the constraints"):
/// whether it may be submitted. `novalidate` and `formnovalidate` skip it. A frame shows no
/// validation message and fires no `invalid` event; the submission just does not happen.
fn frame_form_valid(doc: &Document, form: NodeId, submitter: Option<NodeId>) -> bool {
    if doc
        .element(form)
        .is_some_and(|e| e.attr("novalidate").is_some())
        || submitter
            .and_then(|n| doc.element(n))
            .is_some_and(|e| e.attr("formnovalidate").is_some())
    {
        return true;
    }
    f::form_controls(doc, form)
        .into_iter()
        .all(|id| !doc.will_validate(id) || doc.validity_flags(id) == 0)
}

/// The `multipart/form-data` body (HTML §4.10.21.8) of the entry list: the native list with the
/// file controls in place, or the list a `formdata` listener edited. A file control contributes
/// one part per selected file, or one empty part (`filename=""`, `application/octet-stream`)
/// without a selection. Encoded by the script Fetch encoder, which escapes `"`, CR and LF in
/// names and file names, picks a random boundary, and refuses more than
/// [`MAX_FORM_PARTS`] parts or more than 16 MiB of body (framing included) before it allocates it.
fn multipart(
    doc: &Document,
    form_node: NodeId,
    submitter: Option<NodeId>,
    edited: Option<Vec<(String, String)>>,
    files: Files,
    direction: &dyn Fn(NodeId) -> f::TextDirection,
) -> Result<Submission, SubmissionBlocked> {
    let too_large = SubmissionBlocked::TooLarge {
        limit: MAX_REQUEST_BODY_BYTES,
    };
    let files = files.map_err(|e| match e {
        FormFilesError::TooMany => SubmissionBlocked::TooManyEntries,
        _ => too_large.clone(),
    })?;
    let list_error = |e: f::EntryListError| match e {
        f::EntryListError::TooManyEntries => SubmissionBlocked::TooManyEntries,
        _ => too_large.clone(),
    };
    let empty = |name: String| FormPart::File {
        name,
        filename: String::new(),
        content_type: String::new(),
        bytes: Vec::new(),
    };
    let mut parts = Vec::new();
    let push = |parts: &mut Vec<FormPart>, part: FormPart| {
        if parts.len() >= MAX_FORM_PARTS {
            return Err(SubmissionBlocked::TooManyEntries);
        }
        parts.push(part);
        Ok(())
    };
    match edited {
        Some(entries) => {
            let entries =
                f::edited_entry_list(entries, MAX_REQUEST_BODY_BYTES).map_err(list_error)?;
            let mut by_entry = files.entries.into_iter().peekable();
            for (i, (name, value)) in entries.into_iter().enumerate() {
                // `entries` of `FormFiles` are in increasing index order.
                while by_entry.next_if(|(j, _)| *j < i).is_some() {}
                let part = match by_entry.next_if(|(j, _)| *j == i) {
                    Some((_, file)) => FormPart::File {
                        name,
                        filename: file.name,
                        content_type: file.content_type,
                        bytes: file.bytes,
                    },
                    None => FormPart::Text { name, value },
                };
                push(&mut parts, part)?;
            }
        }
        None => {
            let entries = f::entry_list_with_files(
                doc,
                form_node,
                submitter,
                MAX_REQUEST_BODY_BYTES,
                direction,
            )
            .map_err(list_error)?;
            let mut selections = files.controls;
            for entry in entries {
                match entry {
                    f::Entry::Text { name, value } => {
                        push(&mut parts, FormPart::Text { name, value })?
                    }
                    f::Entry::File { name, control } => {
                        // Each control appears once in the entry list; take its files.
                        let selected = selections
                            .iter()
                            .position(|(id, _)| *id == control)
                            .map(|i| selections.swap_remove(i).1)
                            .unwrap_or_default();
                        if selected.is_empty() {
                            // A selection the realm no longer gives out is not "no file".
                            if doc.files_selected(control) {
                                return Err(SubmissionBlocked::FilesUnavailable);
                            }
                            push(&mut parts, empty(name))?;
                            continue;
                        }
                        for file in selected {
                            push(
                                &mut parts,
                                FormPart::File {
                                    name: name.clone(),
                                    filename: file.name,
                                    content_type: file.content_type,
                                    bytes: file.bytes,
                                },
                            )?;
                        }
                    }
                }
            }
        }
    }
    let (body, content_type) = encode_form_data(&parts).map_err(|_| too_large.clone())?;
    if body.len() > MAX_REQUEST_BODY_BYTES {
        return Err(too_large);
    }
    Ok(Submission { body, content_type })
}

impl View {
    /// Interactive validation precedes submit. Each failing control gets a
    /// cancelable invalid event. Canceling suppresses the message, never the block.
    /// novalidate and formnovalidate skip this check, as does direct form.submit().
    fn validate_form(&mut self, form: NodeId, button: Option<NodeId>) -> bool {
        let Some(p) = self.page.as_mut() else {
            return false;
        };
        let d = &mut p.document;
        if d.element(form)
            .is_some_and(|e| e.attr("novalidate").is_some())
            || button
                .and_then(|n| d.element(n))
                .is_some_and(|e| e.attr("formnovalidate").is_some())
        {
            return true;
        }
        let mut bad = vec![];
        for id in f::form_controls(d, form) {
            if d.will_validate(id) {
                d.mark_interaction(id, true);
                if d.validity_flags(id) != 0 {
                    bad.push(id)
                }
            }
        }
        let mut first = None;
        for &id in &bad {
            use lode_js::dom::{HostEvent, HostTarget};
            if self.dom_dispatch(
                HostTarget::Node(id),
                &HostEvent::new("invalid", false, true),
            ) && first.is_none()
            {
                first = Some(id)
            }
        }
        if let Some(n) = first
            && let Some(p) = self.page.as_mut()
            && p.document.contains(n)
        {
            p.document.report_invalid(n);
            self.set_focus(Some(n), FocusBy::Keyboard);
        }
        bad.is_empty()
    }

    /// Submits `form` as started by `submitter` (a submit button, or `None` for implicit
    /// submission of a form without one). See the module documentation.
    pub(crate) fn submit_form(&mut self, form_node: NodeId, submitter: Option<NodeId>) {
        // A `submit` listener that cancels the event ends the submission: nothing goes out.
        if !self.validate_form(form_node, submitter)
            || !self.dom_form_event("submit", form_node, submitter)
        {
            return;
        }
        let plan = {
            let Some(page) = self.page.as_mut() else {
                return;
            };
            // Selected files live in the script realm; read them (bounded) only for a multipart POST.
            let files = match page.script.as_mut() {
                Some(script) if f::is_multipart_post(&page.document, form_node, submitter) => {
                    script.form_files(&mut page.document, form_node, submitter)
                }
                _ => Ok(FormFiles::default()),
            };
            let direction = control_direction(&page.document, &page.styles);
            plan(
                &page.document,
                &page.url,
                &page.url,
                &page.base,
                form_node,
                submitter,
                None,
                files,
                &direction,
                page.referrer_policy,
            )
        };
        self.apply_form_plan(form_node, plan);
    }

    pub(crate) fn apply_form_plan(&mut self, form_node: NodeId, plan: Plan) {
        match plan {
            Plan::Navigate(entry, target) => {
                if let Some(page) = &self.page
                    && !page.csp.allows_form_action(&entry.url, &page.url, false)
                {
                    self.events.push_back(ViewEvent::FormSubmissionBlocked {
                        form: NodeHandle::of(form_node),
                        reason: SubmissionBlocked::ContentSecurityPolicy,
                    });
                    return;
                }
                // A target that names an iframe of the page loads in that frame (a `POST` with
                // its body and the page's `Origin`), through every check of a frame navigation
                // (URL policy and mixed content, `frame-src`, `X-Frame-Options`, the embedder's
                // policy, the caps).
                if let Some(path) = target.as_deref().and_then(|t| self.named_frame(t))
                    && let Some(page) = &self.page
                {
                    let mut entry = *entry;
                    let form = crate::frames::FrameForm {
                        body: entry.submission.take(),
                        origin: page.origin.clone(),
                        csp: Arc::clone(&page.csp),
                        url: page.url.clone(),
                    };
                    let referrer = entry.referrer.map(|r| *r);
                    self.navigate_frame((&[], &path), entry.url, referrer, false, Some(form));
                    return;
                }
                if entry.url.scheme() == "blob" {
                    self.events.push_back(ViewEvent::FormSubmissionBlocked {
                        form: NodeHandle::of(form_node),
                        reason: SubmissionBlocked::UnsupportedScheme("blob".into()),
                    });
                    return;
                }
                self.request(NavigationCause::FormSubmit, NavTarget::Push(*entry));
            }
            Plan::Blocked(reason) => {
                self.events.push_back(ViewEvent::FormSubmissionBlocked {
                    form: NodeHandle::of(form_node),
                    reason,
                });
            }
        }
    }

    /// Clears the user state of the controls of `form_node`.
    pub(crate) fn reset_form(&mut self, form_node: NodeId) {
        if !self.dom_form_event("reset", form_node, None) {
            return;
        }
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if page.document.reset_form(form_node) > 0 {
            self.state_changed();
        }
    }

    /// A click on the button `node`: submit or reset its form. Nothing for a disabled button,
    /// a button without a form owner and `type=button`.
    pub(crate) fn activate_button(&mut self, node: NodeId) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let doc = &page.document;
        if f::is_disabled(doc, node) {
            return;
        }
        let (Some(kind), Some(form_node)) = (button_kind(doc, node), f::form_owner(doc, node))
        else {
            return;
        };
        match kind {
            ButtonKind::Submit => self.submit_form(form_node, Some(node)),
            ButtonKind::Reset => self.reset_form(form_node),
            ButtonKind::Plain => {}
        }
    }

    /// Enter in the field `node`: implicit submission (see the module documentation).
    pub(crate) fn implicit_submit(&mut self, node: NodeId) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        if let Some((form_node, submitter)) = implicit_submission(&page.document, node) {
            self.submit_form(form_node, submitter);
        }
    }

    /// A click (or Enter or Space) on the button `node` of the frame document at `path`: a
    /// submit button submits its form, a reset button restores the defaults in this document. `activated`: the user's own action (a click, or a key on an
    /// element the user focused); otherwise the rules of a script's submission apply.
    pub(crate) fn activate_frame_button(&mut self, path: &[NodeId], node: NodeId, activated: bool) {
        let Some(frame) = self.page.as_ref().and_then(|p| p.subframes.frame_at(path)) else {
            return;
        };
        let doc = frame.document();
        if f::is_disabled(doc, node) {
            return;
        }
        let (Some(kind), Some(form_node)) = (button_kind(doc, node), f::form_owner(doc, node))
        else {
            return;
        };
        match kind {
            ButtonKind::Submit => self.submit_frame_form(path, form_node, Some(node), activated),
            ButtonKind::Reset => {
                use lode_js::dom::{HostEvent, HostTarget};
                let reset = HostEvent::new("reset", true, true);
                if self.frame_dispatch_ready(path, HostTarget::Node(form_node), &reset)
                    == Some(true)
                {
                    self.update_frame_control(path, |d| d.reset_form(form_node) > 0);
                }
            }
            ButtonKind::Plain => {}
        }
    }

    /// Enter in the field `node` of the frame document at `path`: implicit submission.
    pub(crate) fn frame_implicit_submit(&mut self, path: &[NodeId], node: NodeId, activated: bool) {
        let Some(frame) = self.page.as_ref().and_then(|p| p.subframes.frame_at(path)) else {
            return;
        };
        if let Some((form_node, submitter)) = implicit_submission(frame.document(), node) {
            self.submit_frame_form(path, form_node, submitter, activated);
        }
    }

    /// Submits `form_node` of the frame document at `path`: the sandbox's `allow-forms` first
    /// (no validation, no `submit` event without it), static validation, then the `submit`
    /// event in the frame's own context (canceled, or the frame's scripts not run yet: nothing
    /// is submitted), then the plan.
    fn submit_frame_form(
        &mut self,
        path: &[NodeId],
        form_node: NodeId,
        submitter: Option<NodeId>,
        activated: bool,
    ) {
        let Some(frame) = self.page.as_ref().and_then(|p| p.subframes.frame_at(path)) else {
            return;
        };
        if !frame.sandbox().allows_forms() {
            self.frame_form_blocked(path, SubmissionBlocked::Sandboxed);
            return;
        }
        if !frame_form_valid(frame.document(), form_node, submitter) {
            return;
        }
        use lode_js::dom::{HostEvent, HostTarget};
        let event = HostEvent {
            submitter,
            ..HostEvent::new("submit", true, true)
        };
        if self.frame_dispatch_ready(path, HostTarget::Node(form_node), &event) != Some(true) {
            return;
        }
        // A listener may have changed or removed the form.
        let Some(frame) = self.page.as_ref().and_then(|p| p.subframes.frame_at(path)) else {
            return;
        };
        if !frame.document().contains(form_node) {
            return;
        }
        // File controls of a frame have no selection here; a selection the frame's realm
        // holds is refused by `multipart` rather than sent empty.
        let plan = frame.plan_submission(form_node, submitter, None, Ok(FormFiles::default()));
        self.apply_frame_form_plan(path, plan, activated);
    }

    fn frame_form_blocked(&mut self, path: &[NodeId], reason: SubmissionBlocked) {
        // The form is not a node of the page: the page's `<iframe>` it is in stands for it.
        if let Some(&iframe) = path.first() {
            self.events.push_back(ViewEvent::FormSubmissionBlocked {
                form: NodeHandle::of(iframe),
                reason,
            });
        }
    }

    /// Carries out a frame document's submission plan: `allow-forms`, the frame's CSP
    /// `form-action`, then the target, chosen by the rules of the frame's links (see
    /// `View::frame_destination`): the frame itself or one of its descendants, an ancestor or
    /// a same-origin frame it may navigate, the view only with `allow-top-navigation` (or
    /// `allow-top-navigation-by-user-activation` for a user's click or key, `activated`), and
    /// `_blank` only with `allow-popups` and `allow-popups-to-escape-sandbox`, where it navigates
    /// the view under the same rule as `_top` (a form never opens another view). Anything
    /// else does nothing.
    pub(crate) fn apply_frame_form_plan(&mut self, path: &[NodeId], plan: Plan, activated: bool) {
        let (mut entry, target) = match plan {
            Plan::Navigate(entry, target) => (*entry, target),
            Plan::Blocked(reason) => {
                self.frame_form_blocked(path, reason);
                return;
            }
        };
        let Some(frame) = self.page.as_ref().and_then(|p| p.subframes.frame_at(path)) else {
            return;
        };
        let sandbox = frame.sandbox();
        if !sandbox.allows_forms() {
            self.frame_form_blocked(path, SubmissionBlocked::Sandboxed);
            return;
        }
        if !frame.allows_form_action(&entry.url) {
            self.frame_form_blocked(path, SubmissionBlocked::ContentSecurityPolicy);
            return;
        }
        let mut form = frame.form_source();
        let top = if activated {
            sandbox.allows_top_navigation()
        } else {
            self.frame_script_reaches_view(path)
        };
        let dest = match self.frame_destination(path, target.as_deref(), false) {
            Some(crate::pointer::FrameDest::Frame(dest)) => Some(dest),
            Some(crate::pointer::FrameDest::View) if top => None,
            Some(crate::pointer::FrameDest::NewView) if top => None,
            _ => return,
        };
        if dest.is_none() && entry.url.scheme() == "blob" {
            self.frame_form_blocked(path, SubmissionBlocked::UnsupportedScheme("blob".into()));
            return;
        }
        form.body = entry.submission.take();
        match dest {
            Some(dest) => {
                let referrer = entry.referrer.take().map(|r| *r);
                self.navigate_frame((path, &dest), entry.url, referrer, false, Some(form));
            }
            None => {
                entry.submission = form.body.take();
                entry.form_source = Some(Box::new(form));
                self.request(NavigationCause::FormSubmit, NavTarget::Push(entry));
            }
        }
    }

    /// Whether a script of the frame at `path` may navigate the view without user activation: a
    /// sandboxed frame only with plain `allow-top-navigation`, an unsandboxed one when it is
    /// same-origin with the page at the top, or when the user went into it and clicked or typed
    /// there: a cross-origin frame takes nobody along unasked.
    pub(crate) fn frame_script_reaches_view(&self, path: &[NodeId]) -> bool {
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        page.subframes.frame_at(path).is_some_and(|frame| {
            let sandbox = frame.sandbox();
            if sandbox.active {
                sandbox.allows_scripted_top_navigation()
            } else {
                let above = page.frame_env.outer_origins.iter().flatten().next();
                frame.origin().same_origin(above.unwrap_or(&page.origin))
                    || (frame.window()).is_some_and(|w| self.windows.borrow().used(w))
            }
        })
    }

    /// A click on the `<label>` `label`: activates its labeled control.
    pub(crate) fn activate_label(&mut self, label: NodeId) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let doc = &page.document;
        let Some(control) = labeled_control(doc, label) else {
            return;
        };
        if f::is_disabled(doc, control) {
            return;
        }
        let is_button = button_kind(doc, control).is_some();
        self.set_focus(Some(control), FocusBy::Pointer);
        if is_button {
            self.activate_button(control);
        } else {
            self.activate_toggle(control);
        }
    }
}
