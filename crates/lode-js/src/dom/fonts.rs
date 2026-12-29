//! FontFaceSet bridge. One bounded registry per document, with no JS
//! objects in the loader. Only descriptors and statuses cross back to JS.
use super::{cssom::query, events::shared_of, illegal, lazy};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArrayBuffer};
use lode_css::{FontFaceRule, FontFaceStyle};
use lode_text::{FontContext, ShapingFeature, WebFaceDesc, WebStyle};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Idle,
    Loading,
    Loaded,
    Failed,
}

#[derive(Debug)]
pub struct Face {
    pub rule: FontFaceRule,
    pub css: bool,
    pub member: bool,
    pub requested: bool,
    pub status: Status,
    pub bytes: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct Registry(pub Rc<RefCell<Set>>);
#[derive(Debug)]
pub struct Set {
    pub faces: Vec<Face>,
    committed: bool,
    interested: bool,
    changed: bool,
    delivering: bool,
    max_faces: usize,
    max_bytes: u64,
    left: u64,
    /// The fonts the document's text is set in, which the text of a canvas uses too.
    context: Option<Arc<FontContext>>,
}

impl Registry {
    pub fn new(max_faces: usize, max_bytes: u64, total: u64) -> Self {
        Self(Rc::new(RefCell::new(Set {
            faces: Vec::new(),
            committed: false,
            interested: false,
            changed: false,
            delivering: false,
            max_faces,
            max_bytes,
            left: total,
            context: None,
        })))
    }

    /// The fonts of the document, once it has them.
    pub fn set_context(&self, context: Arc<FontContext>) {
        self.0.borrow_mut().context = Some(context);
    }
}

impl Set {
    pub fn publish(&mut self, id: usize, status: Status) {
        if let Some(face) = self.faces.get_mut(id)
            && face.status != status
        {
            face.status = status;
            self.changed = true;
        }
    }

    /// Preserve wrapper identity when a partial document gets a base URL
    /// at commit and the loader resolves its relative sources.
    pub fn update_css<'a>(
        &mut self,
        rules: impl Iterator<Item = &'a FontFaceRule>,
        committed: bool,
    ) {
        let first = committed && !self.committed;
        self.changed |= first;
        self.committed |= committed;
        let mut live = vec![false; self.faces.len()];
        // The rules mostly come in the order of the faces.
        let mut next = 0;
        for r in rules.take(self.max_faces) {
            let same = |f: &Face| f.css && f.rule == *r;
            let known = (self.faces.get(next).is_some_and(same))
                .then_some(next)
                .or_else(|| self.faces.iter().position(same));
            next = known.unwrap_or(next) + 1;
            if let Some(i) = known {
                live[i] = true;
            } else if first
                && let Some((i, f)) = self.faces.iter_mut().enumerate().find(|(i, f)| {
                    f.css
                        && !live[*i]
                        && f.rule.family == r.family
                        && f.rule.weight == r.weight
                        && f.rule.style == r.style
                })
            {
                f.rule = r.clone();
                live[i] = true;
            } else if self.faces.len() < self.max_faces {
                self.faces.push(Face {
                    rule: r.clone(),
                    css: true,
                    member: true,
                    requested: false,
                    status: Status::Idle,
                    bytes: None,
                });
                live.push(true);
                self.changed = true;
            }
        }
        for (f, active) in self.faces.iter_mut().zip(live) {
            if f.css && f.member != active {
                f.member = active;
                self.changed = true;
            }
        }
    }
}

pub fn web_style(style: FontFaceStyle) -> WebStyle {
    match style {
        FontFaceStyle::Normal => WebStyle::Normal,
        FontFaceStyle::Italic => WebStyle::Italic,
        FontFaceStyle::Oblique(..) => WebStyle::Oblique,
    }
}

/// How the text of a document finds the face of `rule`, which is the `order`th.
pub fn description(rule: &FontFaceRule, order: u32) -> WebFaceDesc {
    WebFaceDesc {
        family: rule.family.to_string(),
        weight: rule.weight,
        style: web_style(rule.style),
        auto_weight: rule.auto.weight,
        width: (!rule.auto.stretch).then_some(rule.stretch),
        slant: match rule.style {
            _ if rule.auto.style => None,
            FontFaceStyle::Normal => Some((0.0, 0.0)),
            FontFaceStyle::Italic => Some((14.0, 14.0)),
            FontFaceStyle::Oblique(from, to) => Some((from, to)),
        },
        features: rule
            .features
            .iter()
            .map(|f| ShapingFeature {
                tag: f.tag,
                value: f.value,
                range: f.range,
            })
            .collect(),
        variations: rule.variations.iter().map(|v| (v.tag, v.value)).collect(),
        unicode_ranges: rule.unicode_range.clone(),
        order,
        ascent_override: rule.ascent_override,
        descent_override: rule.descent_override,
        line_gap_override: rule.line_gap_override,
        size_adjust: rule.size_adjust,
    }
}

fn registry(ctx: &Context) -> JsResult<Registry> {
    ctx.get_data::<Registry>().cloned().ok_or_else(illegal)
}

fn create(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let set = registry(ctx)?;
    let quota = || shared.exc("QuotaExceededError", "FontFace budget exhausted");
    let text = |i: usize| {
        let s = args
            .get(i)
            .and_then(JsValue::as_string)
            .ok_or_else(illegal)?;
        if s.len() > if i == 1 { 262144 } else { 4096 } {
            return Err(quota());
        }
        Ok(s.to_std_string_lossy())
    };
    let buffer = args
        .get(1)
        .and_then(JsValue::as_object)
        .map(JsArrayBuffer::from_object)
        .transpose()?;
    let src = if buffer.is_none() {
        Some(text(1)?)
    } else {
        None
    };
    let mut rule = lode_css::script_font_face(
        &text(0)?,
        src.as_deref(),
        [&text(2)?, &text(3)?, &text(4)?, &text(5)?, &text(6)?],
    )
    .ok_or_else(|| shared.exc("SyntaxError", "Invalid FontFace source or descriptors"))?;
    for source in &mut rule.sources {
        if let lode_css::FontSource::Url { url, .. } = source
            && let Some(resolved) = super::navigation::font_url(&shared, url)
        {
            *url = resolved.into();
        }
    }
    let mut set = set.0.try_borrow_mut().map_err(|_| shared.busy())?;
    let id = set.faces.len();
    if id >= set.max_faces {
        return Err(quota());
    }
    let bytes = if let Some(buf) = buffer {
        // A view refers to a subrange of its backing buffer. Validate that
        // range and the byte budget before making the one owned copy.
        let offset = args
            .get(7)
            .and_then(JsValue::as_number)
            .ok_or_else(illegal)? as usize;
        let length = args
            .get(8)
            .and_then(JsValue::as_number)
            .ok_or_else(illegal)? as usize;
        if offset
            .checked_add(length)
            .is_none_or(|end| end > buf.byte_length(ctx))
        {
            return Err(illegal());
        }
        if length as u64 > set.max_bytes.min(set.left) {
            return Err(quota());
        }
        let b = buf.read(offset, length, ctx).ok_or_else(illegal)?;
        set.left -= length as u64;
        Some(b)
    } else {
        None
    };
    let requested = bytes.is_some();
    set.interested = true;
    set.faces.push(Face {
        rule,
        css: false,
        member: false,
        requested,
        status: Status::Idle,
        bytes,
    });
    if requested {
        shared.doc_mut()?.fonts_changed()
    }
    Ok((id as u32).into())
}

fn action(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let set = registry(ctx)?;
    let mut set = set.0.try_borrow_mut().map_err(|_| shared.busy())?;
    let id = args
        .first()
        .and_then(JsValue::as_number)
        .ok_or_else(illegal)? as usize;
    let f = set.faces.get_mut(id).ok_or_else(illegal)?;
    if let Some(member) = args.get(1).and_then(JsValue::as_boolean) {
        if f.css {
            return Err(shared.exc("InvalidModificationError", "CSS-connected face"));
        }
        f.member = member;
    } else {
        f.requested = true
    }
    shared.doc_mut()?.fonts_changed();
    Ok(JsValue::undefined())
}

fn snapshot(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let set = registry(ctx)?;
    let delivery = args.first().and_then(JsValue::as_boolean) == Some(true);
    if delivery {
        let mut s = set.0.try_borrow_mut().map_err(|_| shared.busy())?;
        if !std::mem::take(&mut s.delivering) {
            return Ok(JsValue::null());
        }
        s.changed = false;
    } else if shared.layout.borrow().is_some() {
        let rules = query(&shared, |h, d| h.font_rules(d))?;
        let mut s = set.0.try_borrow_mut().map_err(|_| shared.busy())?;
        if !s.committed {
            s.update_css(rules.iter(), false)
        }
    }
    let mut set = set.0.try_borrow_mut().map_err(|_| shared.busy())?;
    set.interested = true;
    let rows = set
        .faces
        .iter()
        .map(|f| {
            let r = &f.rule;
            let weight = match r.weight {
                _ if r.auto.weight => "normal".into(),
                (lo, hi) if lo == hi => lo.to_string(),
                (lo, hi) => format!("{lo} {hi}"),
            };
            let style = match r.style {
                FontFaceStyle::Normal => "normal",
                FontFaceStyle::Italic => "italic",
                _ => "oblique",
            };
            let status = match f.status {
                Status::Idle => "unloaded",
                Status::Loading => "loading",
                Status::Loaded => "loaded",
                Status::Failed => "error",
            };
            serde_json::json!([
                f.css,
                f.member,
                status,
                r.family.as_ref(),
                weight,
                style,
                r.unicode_range
            ])
        })
        .collect::<Vec<_>>();
    Ok(JsString::from(serde_json::json!([set.committed, rows]).to_string()).into())
}

/// The fonts of the document of the script context, if it has any yet.
pub(super) fn context(ctx: &Context) -> Option<Arc<FontContext>> {
    ctx.get_data::<Registry>()?
        .0
        .try_borrow()
        .ok()?
        .context
        .clone()
}

impl crate::JsCtx<'_> {
    pub fn set_font_registry(&mut self, registry: Registry) {
        self.ctx.insert_data(registry);
    }
    pub fn pending_fonts(&self) -> bool {
        self.ctx
            .get_data::<Registry>()
            .is_some_and(|s| s.0.try_borrow().is_ok_and(|s| s.interested && s.changed))
    }
    pub fn deliver_fonts(&mut self) -> Result<bool, crate::JsError> {
        if !self.pending_fonts() {
            return Ok(false);
        }
        let Some(set) = self.ctx.get_data::<Registry>().cloned() else {
            return Ok(false);
        };
        set.0.borrow_mut().delivering = true;
        let result = self.eval("__lodeFonts()");
        set.0.borrow_mut().delivering = false;
        result.map(|_| true)
    }
}

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("fonts.js"),
    hooks: &[create, action, snapshot],
};

pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy) -> JsResult<()> {
    if ctx.get_data::<Registry>().is_none() {
        ctx.insert_data(Registry::new(256, 0, 0));
    }
    let global = ctx.global_object();
    let document = super::prototype(ctx, "Document")?;
    let captured = lazy::capture(ctx, include_str!("fonts_capture.js"))?;
    let ensure = lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&document, "fonts", lazy::READ_ONLY),
            (&global, "FontFace", lazy::HIDDEN),
            (&global, "FontFaceSet", lazy::HIDDEN),
            (&global, "FontFaceSetLoadEvent", lazy::HIDDEN),
        ],
        Some(captured),
    )?;
    lazy::delivery(ctx, "__lodeFonts", ensure)
}
