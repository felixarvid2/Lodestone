//! ECMAScript modules for pages (`<script type=module>`, static and dynamic `import`,
//! `import.meta`, import maps).
//!
//! # No I/O here
//!
//! The engine never fetches a module and never touches the filesystem. The host (the
//! `lodestone` crate) fetches a module graph first, with the page's CSP, module CORS, the
//! type-specific MIME checks and integrity. It hands static sources to Boa before linking.
//! Dynamic imports can suspend until the host supplies another complete static graph.
//! Without a document loader, only previously supplied sources can be imported.
//!
//! # Specifiers
//!
//! A specifier is resolved with the HTML "resolve a module specifier" algorithm: the page's
//! [`ImportMap`] first (scopes, then top-level imports, with prefix matches for keys that end
//! in `/`), then as a URL-like specifier (`/`, `./`, `../` or an absolute URL) against the
//! referrer's URL. A bare specifier that the import map does not map is a `TypeError`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::rc::Rc;

use boa_engine::ast::declaration::{ExportDeclaration, ImportAttribute, ImportDeclaration};
use boa_engine::ast::expression::literal::LiteralKind;
use boa_engine::ast::expression::{Expression, ImportCall};
use boa_engine::ast::scope::Scope;
use boa_engine::ast::visitor::{VisitWith, Visitor};
use boa_engine::interner::Interner;
use boa_engine::module::{ModuleLoader, Referrer};
use boa_engine::object::JsObject;
use boa_engine::parser::Parser;
use boa_engine::{
    Context, JsNativeError, JsResult, JsString, JsValue, Module, NativeFunction, Source, js_string,
};
use url::Url;

use crate::{Limits, check_nesting};
mod maps;
pub use maps::PageMap;

/// Distinct modules one context parses; the host's own per-page cap is lower.
pub const MAX_MODULES: usize = 1024;
/// Largest import map accepted, in bytes.
pub const MAX_IMPORT_MAP_BYTES: usize = 256 << 10;
/// Entries (specifier keys plus scope keys plus the keys of every scope) in one import map.
pub const MAX_IMPORT_MAP_ENTRIES: usize = 4096;
/// Module requests one source may make (static imports, re-exports and literal dynamic imports).
pub const MAX_REQUESTS_PER_MODULE: usize = 256;

/// One specifier map: keys (longest first) and their addresses (`None`: blocked).
type SpecifierMap = Vec<(String, Option<Url>)>;

/// Resolves a specifier (second argument) against a base URL (first argument, the referrer's),
/// or says why it cannot.
pub type Resolver = Rc<dyn Fn(&str, &str) -> Result<String, String>>;

/// A type is part of module identity. Network URLs never use the internal
/// prefixes (the host only accepts HTTP(S) and its own blob URLs).
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ModuleType {
    JavaScript,
    Json,
    Css,
}

impl ModuleType {
    fn attribute(name: &str, value: &str) -> Option<Self> {
        match (name, value) {
            ("type", "json") => Some(Self::Json),
            ("type", "css") => Some(Self::Css),
            _ => None,
        }
    }

    /// The private module map key for an already resolved URL.
    pub fn key(self, url: &str) -> String {
        match self {
            Self::JavaScript => url.to_owned(),
            Self::Json => format!("json:{url}"),
            Self::Css => format!("css:{url}"),
        }
    }

    /// Recover the expected type and the unmodified fetch URL.
    pub fn split(key: &str) -> (Self, &str) {
        if let Some(url) = key.strip_prefix("json:") {
            (Self::Json, url)
        } else if let Some(url) = key.strip_prefix("css:") {
            (Self::Css, url)
        } else {
            (Self::JavaScript, key)
        }
    }
}

/// Static edges and literal dynamic imports in a module.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Requests {
    /// Static imports and re-exports: the module cannot link without them.
    pub statics: Vec<String>,
    /// Typed static imports and re-exports.
    pub typed: Vec<(String, ModuleType)>,
    /// Dynamic `import()` calls whose argument is a string literal (and not also static).
    pub dynamics: Vec<String>,
}

/// The module requests of `source`. `Err` is a syntax error (or a source over the limits), in
/// which case the module will fail when it is evaluated.
pub fn module_requests(source: &str, limits: &Limits) -> Result<Requests, String> {
    scan(source, limits, false)
}

/// The document loader leaves syntax diagnostics to Boa at evaluation time.
/// Unsupported attributes and excessive graphs must instead fail before I/O.
pub fn graph_requests(source: &str, limits: &Limits) -> Result<Requests, String> {
    scan(source, limits, true)
}

fn scan(source: &str, limits: &Limits, defer_syntax: bool) -> Result<Requests, String> {
    if source.len() > limits.max_source_bytes {
        return Err("module source is too large".into());
    }
    if !check_nesting(source, limits.max_nesting, limits.max_operator_run) {
        return Err("module source nests too deeply".into());
    }
    let mut interner = Interner::default();
    let module = match Parser::new(Source::from_bytes(source.as_bytes()))
        .parse_module(&Scope::new_global(), &mut interner)
    {
        Ok(module) => module,
        Err(_) if defer_syntax => return Ok(Requests::default()),
        Err(e) => return Err(e.to_string()),
    };
    let mut out = Requests::default();
    let mut dynamic = Imports {
        interner: &interner,
        found: Vec::new(),
        out: &mut out,
    };
    if module.visit_with(&mut dynamic).is_break() {
        return Err("unsupported module attributes or too many requests".into());
    }
    for s in dynamic.found {
        if !out.statics.contains(&s) && !out.dynamics.contains(&s) {
            out.dynamics.push(s);
        }
    }
    if out.statics.len() + out.typed.len() + out.dynamics.len() > MAX_REQUESTS_PER_MODULE {
        return Err(format!(
            "a module may request at most {MAX_REQUESTS_PER_MODULE} modules"
        ));
    }
    Ok(out)
}

struct Imports<'a> {
    out: &'a mut Requests,
    interner: &'a Interner,
    found: Vec<String>,
}

impl Imports<'_> {
    fn edge(
        &mut self,
        sym: boa_engine::interner::Sym,
        attrs: &[ImportAttribute],
    ) -> ControlFlow<()> {
        let text = |sym| self.interner.resolve_expect(sym).to_string();
        let name = text(sym);
        match attrs {
            [] => {
                if !self.out.statics.contains(&name) {
                    self.out.statics.push(name)
                }
            }
            [a] => {
                let Some(kind) = ModuleType::attribute(&text(a.key()), &text(a.value())) else {
                    return ControlFlow::Break(());
                };
                let item = (name, kind);
                if !self.out.typed.contains(&item) {
                    self.out.typed.push(item)
                }
            }
            _ => return ControlFlow::Break(()),
        }
        if self.out.statics.len() + self.out.typed.len() > MAX_REQUESTS_PER_MODULE {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }
}

impl<'ast> Visitor<'ast> for Imports<'_> {
    type BreakTy = ();

    fn visit_import_declaration(&mut self, node: &'ast ImportDeclaration) -> ControlFlow<()> {
        self.edge(node.specifier().sym(), node.attributes())
    }
    fn visit_export_declaration(&mut self, node: &'ast ExportDeclaration) -> ControlFlow<()> {
        if let ExportDeclaration::ReExport {
            specifier,
            attributes,
            ..
        } = node
        {
            self.edge(specifier.sym(), attributes)
        } else {
            node.visit_with(self)
        }
    }
    fn visit_import_call(&mut self, node: &'ast ImportCall) -> ControlFlow<()> {
        if let Expression::Literal(lit) = node.specifier()
            && let LiteralKind::String(sym) = lit.kind()
            && self.found.len() < MAX_REQUESTS_PER_MODULE
        {
            self.found
                .push(self.interner.resolve_expect(*sym).to_string());
        }
        node.visit_with(self)
    }
}

/// A parsed import map (HTML, "import maps"): the top-level `imports` and the `scopes`, each a
/// specifier map sorted so that longer keys come first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportMap {
    imports: SpecifierMap,
    scopes: Vec<(String, SpecifierMap)>,
}

impl ImportMap {
    /// "Parse an import map string" with `base` as the base URL. Problems with single entries
    /// are warnings (the entry is dropped or blocked), returned beside the map; a document that
    /// is not a JSON object, or a top-level `imports` or `scopes` that is not an object, is an
    /// error (the HTML spec throws a `TypeError` there).
    pub fn parse(text: &str, base: &Url) -> Result<(ImportMap, Vec<String>), String> {
        if text.len() > MAX_IMPORT_MAP_BYTES {
            return Err("the import map is too large".into());
        }
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("invalid import map JSON: {e}"))?;
        let serde_json::Value::Object(top) = value else {
            return Err("an import map must be a JSON object".into());
        };
        let mut warnings = Vec::new();
        let mut budget = MAX_IMPORT_MAP_ENTRIES;
        let imports = match top.get("imports") {
            None => Vec::new(),
            Some(serde_json::Value::Object(map)) => {
                specifier_map(map, base, &mut warnings, &mut budget)
            }
            Some(_) => return Err("the import map's \"imports\" must be a JSON object".into()),
        };
        let mut scopes = Vec::new();
        match top.get("scopes") {
            None => {}
            Some(serde_json::Value::Object(map)) => {
                for (prefix, value) in map {
                    if budget == 0 {
                        warnings.push("the import map has too many entries".into());
                        break;
                    }
                    budget -= 1;
                    let serde_json::Value::Object(inner) = value else {
                        return Err(format!(
                            "the import map scope \"{prefix}\" must be an object"
                        ));
                    };
                    let Ok(scope) = base.join(prefix) else {
                        warnings.push(format!("the scope prefix \"{prefix}\" is not a URL"));
                        continue;
                    };
                    let map = specifier_map(inner, base, &mut warnings, &mut budget);
                    scopes.push((scope.to_string(), map));
                }
            }
            Some(_) => return Err("the import map's \"scopes\" must be a JSON object".into()),
        }
        for key in top.keys() {
            if !matches!(key.as_str(), "imports" | "scopes") {
                warnings.push(format!(
                    "the import map key \"{key}\" is not supported and was ignored"
                ));
            }
        }
        scopes.sort_by(|a, b| b.0.cmp(&a.0));
        Ok((ImportMap { imports, scopes }, warnings))
    }

    /// Whether the map has no entries.
    pub fn is_empty(&self) -> bool {
        self.imports.is_empty() && self.scopes.is_empty()
    }

    /// "Resolve a module specifier": `specifier` as imported by the module (or script) at
    /// `base`.
    pub fn resolve(&self, specifier: &str, base: &Url) -> Result<Url, String> {
        let as_url = url_like(specifier, base);
        let normalized = as_url
            .as_ref()
            .map_or_else(|| specifier.to_owned(), Url::to_string);
        let base_s = base.as_str();
        for (prefix, map) in &self.scopes {
            if (prefix == base_s || (prefix.ends_with('/') && base_s.starts_with(prefix.as_str())))
                && let Some(found) = imports_match(&normalized, as_url.as_ref(), map)
            {
                return found;
            }
        }
        if let Some(found) = imports_match(&normalized, as_url.as_ref(), &self.imports) {
            return found;
        }
        as_url.ok_or_else(|| {
            format!(
                "the bare specifier \"{specifier}\" was not remapped to anything; relative \
                 specifiers must start with \"/\", \"./\" or \"../\""
            )
        })
    }
}

/// "Resolve a URL-like module specifier".
fn url_like(specifier: &str, base: &Url) -> Option<Url> {
    if specifier.starts_with('/') || specifier.starts_with("./") || specifier.starts_with("../") {
        return base.join(specifier).ok();
    }
    Url::parse(specifier).ok()
}

/// "Sort and normalize a specifier map".
fn specifier_map(
    map: &serde_json::Map<String, serde_json::Value>,
    base: &Url,
    warnings: &mut Vec<String>,
    budget: &mut usize,
) -> SpecifierMap {
    let mut out = Vec::new();
    for (key, value) in map {
        if *budget == 0 {
            warnings.push("the import map has too many entries".into());
            break;
        }
        *budget -= 1;
        if key.is_empty() {
            warnings.push("an import map key may not be empty".into());
            continue;
        }
        let key = url_like(key, base).map_or_else(|| key.clone(), |u| u.to_string());
        let serde_json::Value::String(address) = value else {
            warnings.push(format!("the address of \"{key}\" must be a string"));
            out.push((key, None));
            continue;
        };
        let Some(address) = url_like(address, base) else {
            warnings.push(format!("the address of \"{key}\" is not a URL"));
            out.push((key, None));
            continue;
        };
        if key.ends_with('/') && !address.as_str().ends_with('/') {
            warnings.push(format!(
                "the address of \"{key}\" must end with \"/\" because the key does"
            ));
            out.push((key, None));
            continue;
        }
        out.push((key, Some(address)));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

/// "Resolve an imports match".
fn imports_match(
    normalized: &str,
    as_url: Option<&Url>,
    map: &[(String, Option<Url>)],
) -> Option<Result<Url, String>> {
    for (key, address) in map {
        if key == normalized {
            return Some(
                address
                    .clone()
                    .ok_or_else(|| format!("the import map blocks \"{normalized}\"")),
            );
        }
        if key.ends_with('/')
            && normalized.starts_with(key.as_str())
            && as_url.is_none_or(|u| u.is_special())
        {
            let Some(address) = address else {
                return Some(Err(format!("the import map blocks \"{normalized}\"")));
            };
            let after = &normalized[key.len()..];
            let Ok(url) = address.join(after) else {
                return Some(Err(format!("\"{normalized}\" does not resolve")));
            };
            if !url.as_str().starts_with(address.as_str()) {
                return Some(Err(format!(
                    "\"{normalized}\" backtracks above its import map prefix"
                )));
            }
            return Some(Ok(url));
        }
    }
    None
}

/// One suspended import. The document loader installs the entire graph
/// before signaling completion. Only the script thread owns this token.
#[derive(Debug)]
pub struct Import {
    pub key: String,
    pub referrer: Option<String>,
    result: Rc<std::cell::Cell<Option<bool>>>,
    wake: std::task::Waker,
}
impl Import {
    /// Wake the original Boa job once, including on failure.
    pub fn finish(self, success: bool) {
        self.result.set(Some(success));
        self.wake.wake();
    }
}
/// Reject immediately if the page has stopped or the pending cap is full.
pub type ImportHost = Rc<dyn Fn(Import) -> bool>;

#[derive(Default)]
struct LoaderState {
    host: Option<ImportHost>,
    keys: HashMap<Module, String>,
    resolver: Option<Resolver>,
    /// The base URL of classic scripts and event handlers that import (their referrer has no
    /// URL of its own).
    base: String,
    document: String,
    sources: HashMap<String, Rc<str>>,
    modules: HashMap<String, Module>,
    /// The response URL of each source whose fetch was redirected (by key).
    response_urls: HashMap<String, String>,
    /// `import.meta.url` of each parsed module, which is also the base its imports resolve
    /// against.
    urls: HashMap<Module, String>,
    limits: Limits,
}

/// The module loader of every context: resolves through the host's resolver and loads only the
/// sources the host added. With no resolver (a standalone context) every import is a
/// `TypeError`, and nothing is ever read from the filesystem.
#[derive(Default)]
pub struct WebModuleLoader {
    state: RefCell<LoaderState>,
}

impl std::fmt::Debug for WebModuleLoader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.state.borrow();
        f.debug_struct("WebModuleLoader")
            .field("resolver", &s.resolver.is_some())
            .field("sources", &s.sources.len())
            .field("modules", &s.modules.len())
            .finish()
    }
}

impl WebModuleLoader {
    pub(crate) fn new(limits: Limits) -> Self {
        WebModuleLoader {
            state: RefCell::new(LoaderState {
                limits,
                ..LoaderState::default()
            }),
        }
    }

    pub(crate) fn set_host(&self, host: ImportHost) {
        self.state.borrow_mut().host = Some(host);
    }

    pub(crate) fn has_host(&self) -> bool {
        self.state.borrow().host.is_some()
    }

    pub(crate) fn set_resolver(&self, base: String, resolver: Resolver) {
        let mut s = self.state.borrow_mut();
        s.document = base.clone();
        s.base = base;
        s.resolver = Some(resolver);
    }

    pub(crate) fn set_base(&self, base: String) {
        self.state.borrow_mut().base = base;
    }

    pub(crate) fn has_resolver(&self) -> bool {
        self.state.borrow().resolver.is_some()
    }

    /// Adds a fetched source under `key` with its response URL; the first source for a key wins
    /// (the module map).
    pub(crate) fn add_source(&self, key: &str, response_url: &str, source: &str) {
        let mut s = self.state.borrow_mut();
        if s.sources.contains_key(key) {
            return;
        }
        s.sources.insert(key.to_owned(), Rc::from(source));
        if key != response_url {
            s.response_urls
                .insert(key.to_owned(), response_url.to_owned());
        }
    }

    pub(crate) fn has_source(&self, url: &str) -> bool {
        self.state.borrow().sources.contains_key(url)
    }

    /// Resolves `specifier` as imported from `base`.
    pub(crate) fn resolve(&self, base: &str, specifier: &str) -> Result<String, String> {
        let resolver = self.state.borrow().resolver.clone();
        match resolver {
            Some(r) => r(base, specifier),
            None => Err("module resolution is disabled for this context".into()),
        }
    }

    /// The source added under `key` while it is not parsed yet (what
    /// [`WebModuleLoader::module`] would parse next).
    pub(crate) fn unparsed_source(&self, key: &str) -> Option<Rc<str>> {
        let s = self.state.borrow();
        if s.modules.contains_key(key) {
            return None;
        }
        s.sources.get(key).cloned()
    }

    /// The module stored under `key` (a URL, or the host's key for an inline module), parsing
    /// its source on first use. `meta_url` is its `import.meta.url` and the base of its imports.
    /// `padded` is the source behind the padding that moves it to its place in the document
    /// (see [`crate::JsContext::eval_module_at`]): parsed instead of the source, which alone
    /// is checked against the limits. Only the root of an evaluation is ever padded.
    pub(crate) fn module(
        &self,
        key: &str,
        meta_url: &str,
        padded: Option<&str>,
        context: &mut Context,
    ) -> JsResult<Module> {
        if let Some(m) = self.state.borrow().modules.get(key) {
            return Ok(m.clone());
        }
        let (source, limits, count) = {
            let s = self.state.borrow();
            let Some(source) = s.sources.get(key).cloned() else {
                return Err(JsNativeError::typ()
                    .with_message(format!("the module {key} was not fetched"))
                    .into());
            };
            (source, s.limits, s.modules.len())
        };
        if count >= MAX_MODULES {
            return Err(JsNativeError::range()
                .with_message("too many modules")
                .into());
        }
        if source.len() > limits.max_source_bytes {
            return Err(JsNativeError::range()
                .with_message(format!("the module {key} is too large"))
                .into());
        }
        let kind = ModuleType::split(key).0;
        if kind != ModuleType::Css
            && !check_nesting(&source, limits.max_nesting, limits.max_operator_run)
        {
            return Err(JsNativeError::syntax()
                .with_message(format!("the module {key} nests too deeply"))
                .into());
        }
        let module = match kind {
            ModuleType::Json => Module::parse_json(JsString::from(source.as_ref()), context)?,
            ModuleType::Css => {
                let sheet = crate::dom::module_sheet(&source, meta_url, context)?;
                Module::from_value_as_default(sheet, context)
            }
            ModuleType::JavaScript => {
                // Attributed to the module's own URL, or muted while a muted script's location is in
                // effect (see `crate::origin`).
                let path = crate::origin::module_path(context, meta_url);
                // Boa 0.22 reads past a final `export { ... }` for a `from` and fails with
                // "abrupt end" at the end of the input, where a semicolon belongs by automatic
                // insertion (Stencil bundles end that way). A trailing line break and empty
                // statement give it the semicolon and change nothing else.
                let text = format!("{}\n;", padded.unwrap_or(&source));
                let src = Source::from_bytes(text.as_bytes());
                match &path {
                    Some(p) => Module::parse(src.with_path(p), None, context)?,
                    None => Module::parse(src, None, context)?,
                }
            }
        };
        let mut s = self.state.borrow_mut();
        s.modules.insert(key.to_owned(), module.clone());
        s.urls.insert(module.clone(), meta_url.to_owned());
        s.keys.insert(module.clone(), key.to_owned());
        Ok(module)
    }
}

impl ModuleLoader for WebModuleLoader {
    async fn load_imported_module(
        self: Rc<Self>,
        referrer: Referrer,
        request: boa_engine::module::ModuleRequest,
        context: &RefCell<&mut Context>,
    ) -> JsResult<Module> {
        let kind = match request.attributes() {
            [] => Some(ModuleType::JavaScript),
            [a] => ModuleType::attribute(
                &a.key().to_std_string_escaped(),
                &a.value().to_std_string_escaped(),
            ),
            _ => None,
        }
        .ok_or_else(|| JsNativeError::typ().with_message("invalid import attributes"))?;
        let (base, parent) = {
            let s = self.state.borrow();
            match &referrer {
                Referrer::Module(m) => (
                    s.urls.get(m).unwrap_or(&s.base).clone(),
                    s.keys.get(m).cloned(),
                ),
                Referrer::Script(_) => {
                    let url = referrer.path().and_then(|p| p.to_str()).filter(|path| {
                        *path != s.document
                            && (path.starts_with("https://") || path.starts_with("http://"))
                    });
                    (url.unwrap_or(&s.base).to_owned(), None)
                }
                _ => (s.base.clone(), None),
            }
        };
        let specifier = request.specifier().to_std_string_escaped();
        let url = self
            .resolve(&base, &specifier)
            .map_err(|e| JsNativeError::typ().with_message(e))?;
        let key = kind.key(&url);
        let host = self.state.borrow().host.clone();
        if !self.has_source(&key)
            && let Some(host) = host
        {
            let result = Rc::new(std::cell::Cell::new(None));
            let mut first = true;
            let ok = std::future::poll_fn(|cx| {
                if first {
                    first = false;
                    if !host(Import {
                        key: key.clone(),
                        referrer: parent.clone(),
                        result: result.clone(),
                        wake: cx.waker().clone(),
                    }) {
                        return std::task::Poll::Ready(false);
                    }
                }
                result
                    .get()
                    .map_or(std::task::Poll::Pending, std::task::Poll::Ready)
            })
            .await;
            if !ok {
                return Err(JsNativeError::typ()
                    .with_message("module fetch failed")
                    .into());
            }
        }
        let meta = self.state.borrow().response_urls.get(&key).cloned();
        self.module(
            &key,
            meta.as_deref().unwrap_or(&url),
            None,
            &mut context.borrow_mut(),
        )
    }

    fn init_import_meta(
        self: Rc<Self>,
        import_meta: &JsObject,
        module: &Module,
        context: &mut Context,
    ) {
        let url = self
            .state
            .borrow()
            .urls
            .get(module)
            .cloned()
            .unwrap_or_default();
        let url = JsString::from(url.as_str());
        let _ = import_meta.set(js_string!("url"), url.clone(), false, context);
        let resolve = NativeFunction::from_copy_closure_with_captures(
            |_, args, base: &JsString, ctx| {
                let specifier = args
                    .first()
                    .cloned()
                    .unwrap_or_default()
                    .to_string(ctx)?
                    .to_std_string_escaped();
                let Some(loader) = ctx.downcast_module_loader::<WebModuleLoader>() else {
                    return Err(JsNativeError::typ()
                        .with_message("module resolution is disabled")
                        .into());
                };
                loader
                    .resolve(&base.to_std_string_escaped(), &specifier)
                    .map(|u| JsValue::from(JsString::from(u.as_str())))
                    .map_err(|e| JsNativeError::typ().with_message(e).into())
            },
            url,
        )
        .to_js_function(context.realm());
        let _ = import_meta.define_property_or_throw(
            js_string!("resolve"),
            boa_engine::property::PropertyDescriptor::builder()
                .value(resolve)
                .writable(true)
                .enumerable(true)
                .configurable(true),
            context,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://a.test/app/index.html").unwrap()
    }

    #[test]
    fn requests_are_static_then_literal_dynamic() {
        let src = "import a from './a.js'; export { b } from \"/b.js\"; import './a.js';\n\
                   const x = 'c'; import(x); import('./d.js').then(() => {});\n\
                   import('./a.js');";
        let r = module_requests(src, &Limits::default()).unwrap();
        assert_eq!(r.statics, ["./a.js", "/b.js"]);
        assert_eq!(r.dynamics, ["./d.js"]);
    }

    #[test]
    fn a_syntax_error_is_reported() {
        assert!(module_requests("import {", &Limits::default()).is_err());
        assert!(module_requests(&"(".repeat(200), &Limits::default()).is_err());
    }

    #[test]
    fn url_like_specifiers_resolve_against_the_base() {
        let map = ImportMap::default();
        assert_eq!(
            map.resolve("./x.js", &base()).unwrap().as_str(),
            "https://a.test/app/x.js"
        );
        assert_eq!(
            map.resolve("../y.js", &base()).unwrap().as_str(),
            "https://a.test/y.js"
        );
        assert_eq!(
            map.resolve("https://b.test/z.js", &base())
                .unwrap()
                .as_str(),
            "https://b.test/z.js"
        );
        assert!(map.resolve("lodash", &base()).is_err());
    }

    #[test]
    fn the_import_map_maps_bare_and_prefix_specifiers() {
        let (map, warnings) = ImportMap::parse(
            r#"{"imports": {"lodash": "/lib/lodash.js", "lib/": "/vendor/lib/",
                "bad/": "/no-slash", "blocked": null}}"#,
            &base(),
        )
        .unwrap();
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert_eq!(
            map.resolve("lodash", &base()).unwrap().as_str(),
            "https://a.test/lib/lodash.js"
        );
        assert_eq!(
            map.resolve("lib/x/y.js", &base()).unwrap().as_str(),
            "https://a.test/vendor/lib/x/y.js"
        );
        assert!(map.resolve("bad/x.js", &base()).is_err());
        assert!(map.resolve("blocked", &base()).is_err());
        // A prefix match may not climb out of its address.
        assert!(map.resolve("lib/../../secret.js", &base()).is_err());
    }

    #[test]
    fn scopes_win_over_top_level_imports() {
        let (map, _) = ImportMap::parse(
            r#"{"imports": {"dep": "/dep-1.js"},
                "scopes": {"/app/": {"dep": "/dep-2.js"}}}"#,
            &base(),
        )
        .unwrap();
        assert_eq!(
            map.resolve("dep", &base()).unwrap().as_str(),
            "https://a.test/dep-2.js"
        );
        let other = Url::parse("https://a.test/other/m.js").unwrap();
        assert_eq!(
            map.resolve("dep", &other).unwrap().as_str(),
            "https://a.test/dep-1.js"
        );
    }

    #[test]
    fn a_malformed_import_map_is_an_error() {
        assert!(ImportMap::parse("[]", &base()).is_err());
        assert!(ImportMap::parse("{", &base()).is_err());
        assert!(ImportMap::parse(r#"{"imports": []}"#, &base()).is_err());
        let big = format!(
            "{{\"imports\": {{\"a\": \"{}\"}}}}",
            "x".repeat(MAX_IMPORT_MAP_BYTES)
        );
        assert!(ImportMap::parse(&big, &base()).is_err());
    }
}

#[cfg(test)]
mod eval_tests {
    use std::rc::Rc;

    use super::ImportMap;
    use crate::{EventLoop, JsError, Limits, LoopLimits, Value};
    use url::Url;

    fn loop_with(map: ImportMap, sources: &[(&str, &str)]) -> EventLoop {
        let mut el = EventLoop::new(Limits::default(), LoopLimits::default());
        let map = Rc::new(map);
        el.js_mut().set_module_resolver(
            "https://a.test/index.html",
            Rc::new(move |base, spec| {
                let base = Url::parse(base).map_err(|e| e.to_string())?;
                map.resolve(spec, &base).map(|u| u.to_string())
            }),
        );
        for (url, src) in sources {
            el.js_mut().add_module_source(url, src);
        }
        el
    }

    fn global(el: &mut EventLoop, expr: &str) -> Value {
        el.js_mut().eval(expr).unwrap()
    }

    #[test]
    fn a_graph_evaluates_dependencies_first() {
        let mut el = loop_with(
            ImportMap::default(),
            &[
                (
                    "https://a.test/main.js",
                    "import { a } from './a.js'; import './b.js'; globalThis.log.push('main:' + a);",
                ),
                (
                    "https://a.test/a.js",
                    "globalThis.log = (globalThis.log || []); log.push('a'); export const a = 1;",
                ),
                ("https://a.test/b.js", "log.push('b');"),
            ],
        );
        el.js_mut()
            .eval_module("https://a.test/main.js", "https://a.test/main.js")
            .unwrap();
        assert_eq!(
            global(&mut el, "log.join()"),
            Value::String("a,b,main:1".into())
        );
    }

    #[test]
    fn a_module_may_end_with_an_export_clause_and_no_semicolon() {
        // Stencil bundles end this way; Boa needed the semicolon (see `module`).
        let mut el = loop_with(
            ImportMap::default(),
            &[
                (
                    "https://a.test/main.js",
                    "import { C, w } from './a.js'; import './b.js'; globalThis.got = C + w",
                ),
                (
                    "https://a.test/a.js",
                    "const n = 1, l = 2;export{n as C,l as w}",
                ),
                ("https://a.test/b.js", "export{}\n"),
            ],
        );
        el.js_mut()
            .eval_module("https://a.test/main.js", "https://a.test/main.js")
            .unwrap();
        assert_eq!(global(&mut el, "got"), Value::Number(3.0));
    }

    #[test]
    fn cycles_link_and_run_once() {
        let mut el = loop_with(
            ImportMap::default(),
            &[
                (
                    "https://a.test/x.js",
                    "import { y } from './y.js'; export function x() { return 'x' + y(); } globalThis.n = (globalThis.n || 0) + 1;",
                ),
                (
                    "https://a.test/y.js",
                    "import { x } from './x.js'; export function y() { return 'y'; } globalThis.m = (globalThis.m || 0) + 1; globalThis.getX = () => x();",
                ),
            ],
        );
        el.js_mut()
            .eval_module("https://a.test/x.js", "https://a.test/x.js")
            .unwrap();
        assert_eq!(
            global(&mut el, "getX() + n + m"),
            Value::String("xy11".into())
        );
    }

    #[test]
    fn a_missing_module_fails_the_graph_and_nothing_runs() {
        let mut el = loop_with(
            ImportMap::default(),
            &[(
                "https://a.test/m.js",
                "import './gone.js'; globalThis.ran = true;",
            )],
        );
        let e = el
            .js_mut()
            .eval_module("https://a.test/m.js", "https://a.test/m.js")
            .unwrap_err();
        assert!(
            matches!(&e, JsError::Thrown(m) if m.contains("TypeError")),
            "{e:?}"
        );
        assert_eq!(
            global(&mut el, "typeof ran"),
            Value::String("undefined".into())
        );
        // Marked handled: not also an unhandled rejection.
        assert!(el.js_mut().take_unhandled_rejections().is_empty());
    }

    #[test]
    fn a_throwing_module_is_an_error() {
        let mut el = loop_with(
            ImportMap::default(),
            &[("https://a.test/m.js", "throw new RangeError('boom');")],
        );
        let e = el
            .js_mut()
            .eval_module("https://a.test/m.js", "https://a.test/m.js")
            .unwrap_err();
        assert!(
            matches!(&e, JsError::Thrown(m) if m.contains("boom")),
            "{e:?}"
        );
        // Reported once, as the module's error: not also an unhandled rejection.
        assert!(el.js_mut().take_unhandled_rejections().is_empty());
        assert!(el.take_unhandled_rejections().is_empty());
    }

    #[test]
    fn import_meta_has_url_and_resolve() {
        let (map, _) = ImportMap::parse(
            r#"{"imports": {"dep": "/lib/dep.js"}}"#,
            &Url::parse("https://a.test/").unwrap(),
        )
        .unwrap();
        let mut el = loop_with(
            map,
            &[(
                "https://a.test/app/m.js",
                "globalThis.meta = [import.meta.url, import.meta.resolve('./x.js'), import.meta.resolve('dep')].join(' ');",
            )],
        );
        el.js_mut()
            .eval_module("https://a.test/app/m.js", "https://a.test/app/m.js")
            .unwrap();
        assert_eq!(
            global(&mut el, "meta"),
            Value::String(
                "https://a.test/app/m.js https://a.test/app/x.js https://a.test/lib/dep.js".into()
            )
        );
    }

    #[test]
    fn bare_specifiers_use_the_import_map() {
        let (map, _) = ImportMap::parse(
            r#"{"imports": {"lib": "/vendor/lib.js"}}"#,
            &Url::parse("https://a.test/").unwrap(),
        )
        .unwrap();
        let mut el = loop_with(
            map,
            &[
                (
                    "https://a.test/m.js",
                    "import v from 'lib'; globalThis.v = v;",
                ),
                ("https://a.test/vendor/lib.js", "export default 42;"),
            ],
        );
        el.js_mut()
            .eval_module("https://a.test/m.js", "https://a.test/m.js")
            .unwrap();
        assert_eq!(global(&mut el, "v"), Value::Number(42.0));
    }

    #[test]
    fn dynamic_import_of_a_fetched_module_resolves() {
        let mut el = loop_with(
            ImportMap::default(),
            &[
                (
                    "https://a.test/m.js",
                    "import('./later.js').then(ns => { globalThis.got = ns.value; });",
                ),
                ("https://a.test/later.js", "export const value = 'ok';"),
            ],
        );
        el.js_mut()
            .eval_module("https://a.test/m.js", "https://a.test/m.js")
            .unwrap();
        assert_eq!(global(&mut el, "got"), Value::String("ok".into()));
        // A classic script imports relative to the document's base URL.
        el.js_mut()
            .eval("import('./later.js').then(ns => { globalThis.again = ns.value; }, e => { globalThis.again = e.name; })")
            .unwrap();
        assert_eq!(global(&mut el, "again"), Value::String("ok".into()));
        el.js_mut()
            .eval("import('./never.js').catch(e => { globalThis.missing = e.name; })")
            .unwrap();
        assert_eq!(
            global(&mut el, "missing"),
            Value::String("TypeError".into())
        );
    }

    #[test]
    fn top_level_await_on_a_pending_promise_is_not_an_error() {
        let mut el = loop_with(
            ImportMap::default(),
            &[(
                "https://a.test/m.js",
                "await new Promise(() => {}); globalThis.after = 1;",
            )],
        );
        el.js_mut()
            .eval_module("https://a.test/m.js", "https://a.test/m.js")
            .unwrap();
        assert_eq!(
            global(&mut el, "typeof after"),
            Value::String("undefined".into())
        );
    }

    #[test]
    fn a_context_without_a_resolver_refuses_imports() {
        let mut el = EventLoop::new(Limits::default(), LoopLimits::default());
        el.js_mut()
            .add_module_source("https://a.test/m.js", "import './x.js';");
        assert!(
            el.js_mut()
                .eval_module("https://a.test/m.js", "https://a.test/m.js")
                .is_err()
        );
    }
}
