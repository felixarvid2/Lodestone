//! The fonts of a worker: what its `FontFace` objects ask for. The page fetches them (see
//! [`Link::font`]); the worker's thread parses them and draws canvas text with them.
use super::realm::Link;
use crate::dom::{
    fetch::Completion,
    fonts::{Registry, Status, description},
};
use lode_css::FontSource;
use lode_text::{FontContext, WebFont};
use std::{collections::HashMap, rc::Rc, sync::Arc};
use url::Url;

const MAX_FACES: usize = 256;
/// Bytes of one font, and of all of a worker.
const MAX_FONT_BYTES: usize = 16 << 20;
const MAX_TOTAL_BYTES: usize = 64 << 20;

pub(super) struct Fonts {
    pub(super) registry: Registry,
    /// With the faces of this worker alone.
    context: Arc<FontContext>,
    link: Rc<Link>,
    /// The faces that wait for a request.
    loads: HashMap<u64, usize>,
    /// The next source of each face to try, and whether text can use it.
    faces: Vec<(usize, bool)>,
    bytes: usize,
}

impl Fonts {
    /// `page` are the fonts of the page's text.
    pub(super) fn new(page: Option<Arc<FontContext>>, link: Rc<Link>) -> Self {
        let context = Arc::new(match page {
            Some(page) => page.fork(),
            None => FontContext::with_bundled_fonts(),
        });
        let registry = Registry::new(MAX_FACES, MAX_FONT_BYTES as u64, MAX_TOTAL_BYTES as u64);
        registry.set_context(context.clone());
        // A worker has no style sheets to wait for.
        registry.0.borrow_mut().update_css(std::iter::empty(), true);
        Self {
            registry,
            context,
            link,
            loads: HashMap::new(),
            faces: vec![],
            bytes: 0,
        }
    }

    /// Starts what script asked for since the last call.
    pub(super) fn pump(&mut self) {
        let count = self.registry.0.borrow().faces.len();
        self.faces.resize(count, (0, true));
        for i in 0..count {
            let (status, requested, member) = {
                let face = &self.registry.0.borrow().faces[i];
                (face.status, face.requested, face.member)
            };
            match status {
                Status::Idle if requested => self.advance(i),
                Status::Loaded if self.faces[i].1 != member => self.enable(i, member),
                _ => {}
            }
        }
    }

    fn enable(&mut self, face: usize, member: bool) {
        self.faces[face].1 = member;
        self.context.enable_web_face(face as u32, member);
    }

    fn publish(&self, face: usize, status: Status) {
        self.registry.0.borrow_mut().publish(face, status);
    }

    /// Loads the bytes of the face, or asks for its next source.
    fn advance(&mut self, face: usize) {
        let bytes = self.registry.0.borrow_mut().faces[face].bytes.take();
        if let Some(bytes) = bytes {
            let status = if self.load(face, bytes) {
                Status::Loaded
            } else {
                Status::Failed
            };
            return self.publish(face, status);
        }
        loop {
            let next = self.faces[face].0;
            let source = (self.registry.0.borrow().faces[face].rule.sources)
                .get(next)
                .cloned();
            let Some(source) = source else {
                return self.publish(face, Status::Failed);
            };
            self.faces[face].0 += 1;
            // The binding made the URL absolute.
            if let FontSource::Url { url, .. } = &source
                && source.is_supported()
                && self.bytes < MAX_TOTAL_BYTES
                && let Ok(mut url) = Url::parse(url)
            {
                url.set_fragment(None);
                if let Some(id) = self.link.font(url) {
                    self.loads.insert(id, face);
                    return self.publish(face, Status::Loading);
                }
            }
        }
    }

    fn load(&mut self, face: usize, bytes: Vec<u8>) -> bool {
        self.bytes = self.bytes.saturating_add(bytes.len());
        if bytes.len() > MAX_FONT_BYTES || self.bytes > MAX_TOTAL_BYTES {
            return false;
        }
        let desc = description(&self.registry.0.borrow().faces[face].rule, face as u32);
        let Ok(font) = WebFont::parse(bytes) else {
            return false;
        };
        let member = self.registry.0.borrow().faces[face].member;
        let added = self.context.add_web_face(desc, &font).is_ok();
        if added {
            self.enable(face, member);
        }
        added
    }

    /// The answer to a request, given back when it was not for a font.
    pub(super) fn fetched(&mut self, done: Completion) -> Option<Completion> {
        let Some(face) = self.loads.remove(&done.id) else {
            return Some(done);
        };
        self.link.settle(done.id);
        let loaded = done.result.is_ok_and(|r| self.load(face, r.body));
        if loaded {
            self.publish(face, Status::Loaded)
        } else {
            self.advance(face)
        }
        None
    }
}
