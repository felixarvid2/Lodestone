//! Faces chosen for a style: the whole `font-family` list and the variable axes.
//!
//! A family list is looked through for every character (CSS Fonts 4 §5.3), while the metrics of a
//! line come from the *first available font*, the first face whose `unicode-range` has the space
//! character (§5.2). One [`FontId`] has to stand for both, so a list that names a web family gets
//! an id of its own (a *stack*, [`FontContext::select_styled`]): its metrics are those of the first
//! available font, and shaping tries the faces of the list in order. Glyphs always carry the id of
//! the face they were shaped with, never that of a stack.
//!
//! A variable web face gets the requested weight, width and slant on its `wght`, `wdth` and `slnt`
//! axes, clamped to the ranges its `@font-face` rule declares, or to those of the font where the
//! rule declares none (§2.5). A `font-variation-settings` descriptor in the rule overrides those
//! values, and `font-optical-sizing` and the element's `font-variation-settings` override the
//! descriptor (§7.2). A face that stays below a weight of 600 is emboldened for a request of 600
//! or more, unless its file is a bold one; its advances stay the same. (Many pages declare the bold
//! file of a family as a family of its own, at the normal weight.)
//!
//! Stacks and instances share the ids and the cap of [`MAX_VARIATION_INSTANCES`].

use std::sync::Arc;

use crate::web::{VARIATION_ID_BASE, VariationEntry, WebFace, WebStyle};
use crate::{
    Face, FontContext, FontId, FontQuery, MAX_VARIATION_INSTANCES, WEB_FONT_ID_BASE, system_base_id,
};

/// Most families of a list that are looked at.
const MAX_STACK_FAMILIES: usize = 64;

/// What a style asks of its faces, besides the families and the [`FontQuery`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FaceStyle {
    /// `font-weight`, 1 to 1000.
    pub weight: u16,
    /// `font-stretch` in percent.
    pub width: f32,
    /// The slant in degrees, clockwise (`font-style`; 0 for `normal`).
    pub slant: f32,
    /// `font-synthesis-weight` is not `none`.
    pub synthesize_bold: bool,
}

/// One entry of a stack.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Candidate {
    /// The faces of a web family (lowercase name).
    Family(Box<str>),
    /// A system, bundled or generic face.
    Face(u16),
}

/// A [`FaceStyle`] with its floats as bits, so that it can be a key.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
struct StyleKey {
    weight: u16,
    italic: bool,
    width: u32,
    slant: u32,
    synthesize_bold: bool,
}

/// What a stack was made for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Request {
    style: StyleKey,
    faces: Arc<[Candidate]>,
    settings: Vec<([u8; 4], u32)>,
}

impl Request {
    /// Whether a regular face is to be emboldened for the text of this stack.
    pub(crate) fn wants_synthetic_bold(&self) -> bool {
        self.style.synthesize_bold && self.style.weight >= 600
    }
}

/// The key of a registry entry: a stack on its first available face, or an instance of a face at
/// normalized coordinates, emboldened or not.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Stack(u16, Request),
    Instance(u16, Vec<i16>, bool),
}

fn number(bits: u32, or: f32) -> f32 {
    let v = f32::from_bits(bits);
    if v.is_finite() { v } else { or }
}

fn within(v: f32, range: Option<(f32, f32)>) -> f32 {
    range.map_or(v, |(lo, hi)| v.max(lo).min(hi))
}

/// Whether the file says that it is a bold one.
pub(crate) fn is_bold_file(face: &Face) -> bool {
    use skrifa::raw::TableProvider;
    let os2 = face.font.tables().os2();
    os2.is_ok_and(|t| t.us_weight_class() >= 600)
}

/// Whether the file says that it is an italic or oblique one.
fn is_leaning_file(face: &Face) -> bool {
    use skrifa::raw::TableProvider;
    // `fsSelection`: bit 0 is ITALIC, bit 9 OBLIQUE.
    let os2 = face.font.tables().os2();
    os2.is_ok_and(|t| t.fs_selection().bits() & 0x201 != 0)
}

impl FontContext {
    /// `read` on the web face `id` of this context or of a linked one of the same page.
    pub(crate) fn with_web<T>(&self, id: u16, mut read: impl FnMut(&WebFace) -> T) -> Option<T> {
        if let Ok(web) = self.web.read()
            && let Some(f) = web.get(id)
        {
            return Some(read(f));
        }
        let children = self.linked.children.read().ok()?;
        children.iter().find_map(|w| {
            let child = w.upgrade()?;
            let web = child.web.read().ok()?;
            web.get(id).map(&mut read)
        })
    }

    fn entry<T>(&self, font: FontId, read: impl Fn(&VariationEntry) -> T) -> Option<T> {
        if font.0 >= WEB_FONT_ID_BASE {
            return None;
        }
        let index = usize::from(font.0.checked_sub(VARIATION_ID_BASE)?);
        let registry = self.linked.variations.lock().ok()?;
        registry.entries.get(index).map(read)
    }

    /// The face a stack or an instance is made from, if `font` is one.
    pub(crate) fn variation_base(&self, font: FontId) -> Option<FontId> {
        self.entry(font, |e| e.base)
    }

    /// The varied face behind an instance, if `font` is one.
    pub(crate) fn variation_face(&self, font: FontId) -> Option<Arc<Face>> {
        self.entry(font, |e| e.face.clone())?
    }

    /// The face id glyphs of `font` carry: the first available face of a stack, else `font`.
    pub(crate) fn glyph_font(&self, font: FontId) -> FontId {
        self.entry(font, |e| e.glyphs).flatten().unwrap_or(font)
    }

    pub(crate) fn stack_request(&self, font: FontId) -> Option<Arc<Request>> {
        self.entry(font, |e| e.request.clone())?
    }

    /// Whether glyphs of `font` are drawn emboldened although its advances are not.
    pub(crate) fn emboldens(&self, font: FontId) -> bool {
        self.entry(font, |e| e.bold).unwrap_or(false)
    }

    /// Whether the outlines of the face already lean, so that a synthetic oblique must not lean
    /// them once more. Ask for each glyph: a fallback face of the same run may be upright.
    pub fn is_slanted(&self, font: FontId) -> bool {
        if font.is_bundled_italic() || self.entry(font, |e| e.slanted).unwrap_or(false) {
            return true;
        }
        let base = self.variation_base(font).unwrap_or(font);
        if base.0 >= WEB_FONT_ID_BASE {
            return self
                .with_web(base.0, |f| f.style != WebStyle::Normal)
                .unwrap_or(false)
                || self.face(base).is_some_and(|f| is_leaning_file(&f));
        }
        FontId(system_base_id(base.0)).is_system_face()
            && self.face(base).is_some_and(|f| is_leaning_file(&f))
    }

    /// The font for a style: as [`FontContext::select_named_width`], but a list that names a
    /// loaded web family gives a stack, which shapes each character with the first face of the
    /// list that has it, at the weight, width and slant of `style`.
    pub fn select_styled<S: AsRef<str>>(
        &self,
        query: &FontQuery,
        names: &[S],
        style: &FaceStyle,
    ) -> FontId {
        let names = &names[..names.len().min(MAX_STACK_FAMILIES)];
        let plain = || self.select_named_width(query, names, style.synthesize_bold, style.width);
        let has_web = self
            .web
            .read()
            .is_ok_and(|w| !w.faces.is_empty() && names.iter().any(|n| w.has_family(n.as_ref())));
        if !has_web {
            return plain();
        }
        let mut faces: Vec<Candidate> = Vec::new();
        let mut first: Option<FontId> = None;
        for name in names {
            let family = name.as_ref().to_ascii_lowercase();
            let web = self.web.read().ok().filter(|w| w.has_family(&family));
            if let Some(web) = web {
                first = first.or_else(|| {
                    let order = web.ordered(&family, style.weight, query.italic, style.width);
                    let i = order.into_iter().find(|&i| web.faces[i].range_has(' '))?;
                    web.id_of(i).map(FontId)
                });
                faces.push(Candidate::Family(family.into()));
                continue;
            }
            drop(web);
            if let Some(id) = self.named_face(query, &[name], false, style.width) {
                first = first.or(Some(id));
                faces.push(Candidate::Face(id.0));
            }
        }
        let generic = self.select_with(query, style.synthesize_bold);
        faces.push(Candidate::Face(generic.0));
        let request = Request {
            style: StyleKey {
                weight: style.weight,
                italic: query.italic,
                width: style.width.to_bits(),
                slant: style.slant.to_bits(),
                synthesize_bold: style.synthesize_bold,
            },
            faces: faces.into(),
            settings: Vec::new(),
        };
        self.stack(first.unwrap_or(generic), request)
    }

    /// The stack `request` on the first available face `base`.
    fn stack(&self, base: FontId, request: Request) -> FontId {
        let key = Key::Stack(base.0, request.clone());
        if let Some(id) = self.registered(&key) {
            return id;
        }
        let real = self.instance(base, &request);
        self.register(
            key,
            VariationEntry {
                base,
                face: self.variation_face(real),
                glyphs: Some(real),
                bold: self.emboldens(real),
                slanted: self.entry(real, |e| e.slanted).unwrap_or(false),
                request: Some(Arc::new(request)),
            },
        )
        .unwrap_or(real)
    }

    fn registered(&self, key: &Key) -> Option<FontId> {
        let registry = self.linked.variations.lock().ok()?;
        registry.map.get(key).copied().map(FontId)
    }

    fn register(&self, key: Key, entry: VariationEntry) -> Option<FontId> {
        let mut registry = self.linked.variations.lock().ok()?;
        if let Some(&id) = registry.map.get(&key) {
            return Some(FontId(id));
        }
        if registry.entries.len() >= MAX_VARIATION_INSTANCES {
            return None;
        }
        let id = VARIATION_ID_BASE + u16::try_from(registry.entries.len()).ok()?;
        registry.entries.push(entry);
        registry.map.insert(key, id);
        Some(FontId(id))
    }

    /// Applies user-space variation `settings` (`tag`, value) to `font` and returns the id of the
    /// result (the same id for the same location, at most [`MAX_VARIATION_INSTANCES`] per page).
    /// Axes the face does not have are ignored; when no axis changes or the cap is reached, the
    /// face itself is returned. On a stack they hold for each of its variable web faces.
    pub fn vary_font(&self, font: FontId, settings: &[([u8; 4], f32)]) -> FontId {
        let base = self.variation_base(font).unwrap_or(font);
        let Some(request) = self.stack_request(font) else {
            if settings.is_empty() || self.synthetic_base(base).is_some() {
                return base;
            }
            return self.at(base, settings, false, false);
        };
        let mut request = Request::clone(&request);
        // Every font size has its own `opsz`: only a font that has the axis gets a stack for each.
        let optical = self.face(base).and_then(|f| {
            let axis = f.font.axes().get_by_tag(skrifa::Tag::new(b"opsz"))?;
            Some((axis.min_value(), axis.max_value()))
        });
        request.settings = settings
            .iter()
            .filter(|(tag, v)| v.is_finite() && (tag != b"opsz" || optical.is_some()))
            .map(|&(tag, v)| {
                let v = if &tag == b"opsz" {
                    within(v, optical)
                } else {
                    v
                };
                (tag, v.to_bits())
            })
            .collect();
        if request.settings.is_empty() {
            return font;
        }
        self.stack(base, request)
    }

    /// The face `base` as `request` wants it.
    pub(crate) fn instance(&self, base: FontId, request: &Request) -> FontId {
        let style = &request.style;
        let explicit = || {
            request
                .settings
                .iter()
                .map(|&(tag, v)| (tag, number(v, 0.0)))
        };
        let Some((weight, auto_weight, width, slant)) =
            self.with_web(base.0, |f| (f.weight, f.auto_weight, f.width, f.slant))
        else {
            let settings: Vec<([u8; 4], f32)> = explicit().collect();
            if settings.is_empty() || self.synthetic_base(base).is_some() {
                return base;
            }
            return self.at(base, &settings, false, false);
        };
        let Some(face) = self.face(base) else {
            return base;
        };
        let axes = face.font.axes();
        let has = |tag: &[u8; 4]| axes.get_by_tag(skrifa::Tag::new(tag)).is_some();
        let own_range = auto_weight && has(b"wght");
        let bold = style.synthesize_bold
            && style.weight >= 600
            && !own_range
            && weight.1.max(1) < 600
            && !is_bold_file(&face);
        let mut settings: Vec<([u8; 4], f32)> = Vec::new();
        let mut slanted = false;
        if !axes.is_empty() {
            let wanted = f32::from(style.weight);
            let range = (!own_range).then(|| (f32::from(weight.0), f32::from(weight.1)));
            settings.push((*b"wght", within(wanted, range)));
            settings.push((*b"wdth", within(number(style.width, 100.0), width)));
            let lean = within(number(style.slant, 0.0), slant);
            // `slnt` counts counter-clockwise.
            settings.push((*b"slnt", -lean));
            // Some variable faces offer only the binary italic axis. Do
            // not apply both mechanisms to the same requested slant.
            if !has(b"slnt") && has(b"ital") {
                settings.push((*b"ital", if lean == 0. { 0. } else { 1. }));
            }
            // The `font-variation-settings` descriptor defaults override the basic properties
            // and are overridden by optical sizing and the element's settings (CSS Fonts 4 §7.2).
            self.with_web(base.0, |f| {
                for &(tag, value) in &f.variations {
                    settings.retain(|(t, _)| *t != tag);
                    settings.push((tag, value));
                }
            });
            for (tag, value) in explicit() {
                settings.retain(|(t, _)| *t != tag);
                settings.push((tag, value));
            }
            slanted = settings
                .iter()
                .any(|(tag, v)| matches!(tag, b"ital" | b"slnt") && has(tag) && *v != 0.);
        }
        self.at(base, &settings, bold, slanted)
    }

    /// The face `base` at the user-space location `settings`.
    fn at(&self, base: FontId, settings: &[([u8; 4], f32)], bold: bool, slanted: bool) -> FontId {
        let Some(face) = self.face(base) else {
            return base;
        };
        let varied = (!face.font.axes().is_empty()).then(|| {
            let vars = settings
                .iter()
                .filter(|(_, v)| v.is_finite())
                .map(|&(tag, value)| (skrifa::Tag::new(&tag), value));
            face.font.instance_builder().variations(vars).build()
        });
        let coords: Vec<i16> = varied
            .iter()
            .flat_map(|f| f.normalized_coords())
            .map(|c| c.to_bits())
            .collect();
        let moved = coords.iter().any(|&b| b != 0);
        if !moved && !bold {
            return base;
        }
        let key = Key::Instance(base.0, if moved { coords } else { Vec::new() }, bold);
        if let Some(id) = self.registered(&key) {
            return id;
        }
        let face = match varied {
            Some(font) if moved => Some(Arc::new(face.varied(font))),
            _ => self.web_face(base.0),
        };
        self.register(
            key,
            VariationEntry {
                base,
                face,
                glyphs: None,
                bold,
                slanted,
                request: None,
            },
        )
        .unwrap_or(base)
    }

    /// The faces of a stack in order, as ids of unvaried faces.
    pub(crate) fn stack_faces(&self, request: &Request) -> Vec<FontId> {
        let mut out = Vec::new();
        let Ok(web) = self.web.read() else {
            return out;
        };
        for face in request.faces.iter() {
            match face {
                Candidate::Face(id) => out.push(FontId(*id)),
                Candidate::Family(name) => {
                    let s = &request.style;
                    let order = web.ordered(name, s.weight, s.italic, number(s.width, 100.0));
                    out.extend(order.into_iter().filter_map(|i| web.id_of(i)).map(FontId));
                }
            }
        }
        out
    }
}
