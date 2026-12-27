//! Bounded copies of script data. Store a graph of indices, with no
//! references to objects from a page that may have been unloaded.

use std::{collections::HashMap, sync::Arc};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};

use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue, js_string, object::builtins::JsArray,
    property::PropertyKey,
};

use super::super::{
    canvas::bitmap,
    errors::exception,
    illegal,
    storage::indexed::Key,
    transferables::Transferables,
    web::{subtle, wasm},
};
use boa_engine::{
    JsBigInt, Script, Source,
    object::builtins::{JsArrayBuffer, JsProxy},
};
use lode_image::DecodedImage;

struct Codec(JsObject);

pub(in crate::dom) fn install_copier(ctx: &mut Context, blob: JsValue) -> JsResult<()> {
    let factory =
        Script::parse(Source::from_bytes(include_str!("clone.js")), None, ctx)?.evaluate(ctx)?;
    let f = factory
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[blob], ctx)?;
    ctx.insert_data(Codec(f.as_callable().ok_or_else(illegal)?));
    Ok(())
}

/// The record of what the lazy bindings add to the codec (`clones` in `primordials.js`).
struct Lent(JsObject);

/// Lets the codec copy what a lazy binding defines, once `ensure` ran: `ImageData` ("canvas"),
/// `WebAssembly.Module` ("wasm") and `CryptoKey` ("crypto").
pub(in crate::dom) fn lend(
    ctx: &mut Context,
    record: &JsObject,
    name: &str,
    ensure: JsObject,
) -> JsResult<()> {
    let lent = record
        .get(js_string!("clones"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    lent.set(JsString::from(name), ensure, true, ctx)?;
    ctx.insert_data(Lent(lent));
    Ok(())
}

/// Calls the codec with `args` and what the lazy bindings lent it.
fn codec<const N: usize>(ctx: &mut Context, args: [JsValue; N]) -> JsResult<JsValue> {
    let f = ctx.get_data::<Codec>().ok_or_else(illegal)?.0.clone();
    let lent = ctx.get_data::<Lent>().map(|l| l.0.clone());
    let mut all = Vec::with_capacity(N + 1);
    all.push(lent.map_or_else(JsValue::null, JsValue::from));
    all.extend(args);
    f.call(&JsValue::undefined(), &all, ctx)
}

/// Whether `o` is an object of a lazy binding that a message can move. An error if it was already.
pub(in crate::dom) fn movable(o: &JsObject, ctx: &mut Context) -> JsResult<bool> {
    Ok(o.is_ordinary() && codec(ctx, [3.into(), o.clone().into()])?.to_boolean())
}

/// Takes from `o`, which is [`movable`], what the message has now.
pub(in crate::dom) fn moved(o: &JsObject, ctx: &mut Context) -> JsResult<()> {
    codec(ctx, [4.into(), o.clone().into()]).map(drop)
}

/// Whether `o` is a plain object by its prototype too, so that no codec has to look at it.
fn plain(o: &JsObject, ctx: &mut Context) -> JsResult<bool> {
    let Some(proto) = o.get_prototype_of(ctx)? else {
        return Ok(true);
    };
    let object = ctx.intrinsics().constructors().object().prototype();
    Ok(JsObject::equals(&proto, &object))
}

pub const MAX_STATE_BYTES: usize = 1 << 20;
/// The most a copy may charge that script gets back or sends: `structuredClone` and messages.
pub(in crate::dom) const MAX_DATA_BYTES: usize = 16 << 20;
/// The most properties and entries in one copy.
const MAX_ITEMS: usize = 1 << 18;

#[derive(Clone, Debug)]
pub struct HistoryState(Arc<Graph>);

#[derive(Debug)]
struct Graph {
    charge: usize,
    root: Value,
    nodes: Vec<Node>,
}

#[derive(Debug, Default)]
struct Node {
    bytes: Option<Vec<u8>>,
    module: Option<Arc<lode_wasm::Module>>,
    /// What the handle of a `CryptoKey` holds. The object itself is a node with that name as kind.
    key: Option<Arc<subtle::Held>>,
    /// The pixels of an `ImageBitmap`, likewise.
    bitmap: Option<Arc<DecodedImage>>,
    kind: String,
    fields: Vec<Value>,
    length: Option<u32>,
    properties: Vec<(Vec<u16>, Value)>,
}

#[derive(Debug)]
enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    // Boa BigInts hold a thread-local Rc. Only owned digits cross a realm.
    BigInt(String),
    Text(Vec<u16>),
    Ref(usize),
    Port(usize),
}

struct Writer<'a> {
    proto: &'a JsObject,
    left: usize,
    ids: HashMap<JsObject, usize>,
    ports: &'a [JsObject],
    /// What moves with the message and is no port or buffer.
    moved: &'a [JsObject],
    todo: Vec<(JsObject, usize)>,
    depth: usize,
    items: usize,
    /// Modules can be copied: the copy is for a script that runs now, and is not stored.
    modules: bool,
}

impl Writer<'_> {
    fn charge(&mut self, n: usize) -> JsResult<()> {
        self.left = self.left.checked_sub(n).ok_or_else(|| {
            exception(
                self.proto,
                "QuotaExceededError",
                "the data is too large to copy",
            )
        })?;
        Ok(())
    }

    fn text(&mut self, s: &JsString) -> JsResult<Vec<u16>> {
        self.charge(s.len().saturating_mul(2))?;
        Ok(s.iter().collect())
    }

    fn value(&mut self, v: &JsValue) -> JsResult<Value> {
        self.charge(8)?;
        if v.is_null() {
            return Ok(Value::Null);
        }
        if v.is_undefined() {
            return Ok(Value::Undefined);
        }
        if let Some(b) = v.as_boolean() {
            return Ok(Value::Bool(b));
        }
        if let Some(n) = v.as_number() {
            return Ok(Value::Number(n));
        }
        if let Some(s) = v.as_string() {
            return self.text(&s).map(Value::Text);
        }
        if let Some(n) = v.as_bigint() {
            let digits = n.to_string_radix(16);
            self.charge(digits.len())?;
            return Ok(Value::BigInt(digits));
        }
        if let Some(o) = v.as_object()
            && !o.is_callable()
            && JsProxy::from_object(o.clone()).is_err()
        {
            if let Some(i) = self.ports.iter().position(|p| JsObject::equals(p, &o)) {
                return Ok(Value::Port(i));
            }
            if self.depth >= 64 && !self.ids.contains_key(&o) {
                return Err(exception(
                    self.proto,
                    "QuotaExceededError",
                    "Clone depth exceeded",
                ));
            }
            let id = *self.ids.entry(o.clone()).or_insert_with(|| {
                self.todo.push((o, self.depth + 1));
                self.todo.len() - 1
            });
            return Ok(Value::Ref(id));
        }
        Err(exception(
            self.proto,
            "DataCloneError",
            "Value cannot be cloned",
        ))
    }

    fn node(&mut self, o: &JsObject, ctx: &mut Context) -> JsResult<Node> {
        if let Ok(buf) = JsArrayBuffer::from_object(o.clone()) {
            let data = buf
                .to_vec(ctx)
                .ok_or_else(|| exception(self.proto, "DataCloneError", "Detached buffer"))?;
            self.charge(data.len())?;
            return Ok(Node {
                bytes: Some(data),
                ..Default::default()
            });
        }
        if let Some(module) = wasm::module_of(o) {
            if !self.modules {
                let message = "A WebAssembly.Module cannot be stored";
                return Err(exception(self.proto, "DataCloneError", message));
            }
            return Ok(Node {
                module: Some(module),
                ..Default::default()
            });
        }
        if let Some(key) = subtle::held(o) {
            self.charge(key.size())?;
            return Ok(Node {
                key: Some(key),
                ..Default::default()
            });
        }
        if let Some(source) = bitmap::held(o) {
            let Some((pixels, true)) = source.filter(|_| self.modules) else {
                let message = "The ImageBitmap cannot be copied";
                return Err(exception(self.proto, "DataCloneError", message));
            };
            // Shared, so what counts is how much a queue of messages can keep.
            self.charge(pixels.width() as usize * pixels.height() as usize)?;
            return Ok(Node {
                bitmap: Some(pixels),
                ..Default::default()
            });
        }
        let ordinary = o.is_ordinary();
        if !o.is_array() && !(ordinary && plain(o, ctx)?) {
            let info = {
                let moved = self.moved.iter().any(|m| JsObject::equals(m, o));
                let args = [0.into(), o.clone().into(), ordinary.into(), moved.into()];
                codec(ctx, args)?
            };
            if let Some(obj) = info.as_object() {
                let a = JsArray::from_object(obj)?;
                let kind = a
                    .get(0u32, ctx)?
                    .as_string()
                    .ok_or_else(illegal)?
                    .to_std_string_lossy();
                let n = a.length(ctx)? as usize - 1;
                self.items += n;
                if self.items > MAX_ITEMS {
                    return Err(exception(
                        self.proto,
                        "QuotaExceededError",
                        "Too many entries",
                    ));
                }
                let mut fields = Vec::with_capacity(n);
                for i in 1..=n {
                    fields.push(self.value(&a.get(i as u32, ctx)?)?)
                }
                return Ok(Node {
                    kind,
                    fields,
                    ..Default::default()
                });
            }
            if !ordinary {
                return Err(exception(
                    self.proto,
                    "DataCloneError",
                    "Unsupported object",
                ));
            }
        }
        let length = if o.is_array() {
            let n = o
                .get(js_string!("length"), ctx)?
                .as_number()
                .unwrap_or_default() as u32;
            self.charge(n as usize)?;
            Some(n)
        } else {
            None
        };
        // Avoid allocating an entire property list for dense indexed objects
        // just to reject it. The length check alone misses ordinary objects.
        let left = MAX_ITEMS - self.items;
        if o.element_indices(left + 1, ctx)?.len() > left {
            return Err(exception(
                self.proto,
                "QuotaExceededError",
                "too many properties to copy",
            ));
        }
        let keys = o.own_property_keys(ctx)?;
        self.items += keys.len();
        if self.items > MAX_ITEMS {
            return Err(exception(
                self.proto,
                "QuotaExceededError",
                "too many properties to copy",
            ));
        }
        let mut properties = Vec::new();
        for key in keys {
            if matches!(key, PropertyKey::Symbol(_)) {
                continue;
            }
            let Some(descriptor) = o.get_own_property(key.clone(), ctx)? else {
                continue;
            };
            if descriptor.enumerable() != Some(true) {
                continue;
            }
            let v = match descriptor.value() {
                Some(v) => v.clone(),
                None => o.get(key.clone(), ctx)?,
            };
            let k = match key {
                PropertyKey::String(s) => self.text(&s)?,
                _ => self.text(&JsString::from(key.to_string()))?,
            };
            properties.push((k, self.value(&v)?));
        }
        Ok(Node {
            length,
            properties,
            ..Default::default()
        })
    }
}

impl HistoryState {
    pub(in crate::dom) fn copy(
        value: &JsValue,
        proto: &JsObject,
        ctx: &mut Context,
    ) -> JsResult<Self> {
        Self::bounded_copy(value, proto, ctx, &[], MAX_STATE_BYTES)
    }

    /// A copy to keep (`StructuredSerializeForStorage`).
    pub(in crate::dom) fn bounded_copy(
        value: &JsValue,
        proto: &JsObject,
        ctx: &mut Context,
        ports: &[JsObject],
        available: usize,
    ) -> JsResult<Self> {
        Self::make(value, proto, ctx, (ports, &[], false), available)
    }

    /// A copy for another script, or the same one.
    pub(in crate::dom) fn message_copy(
        value: &JsValue,
        proto: &JsObject,
        ctx: &mut Context,
        transfer: &Transferables,
        available: usize,
    ) -> JsResult<Self> {
        let moved = (&*transfer.others, &*transfer.canvases, true);
        Self::make(value, proto, ctx, moved, available)
    }

    fn make(
        value: &JsValue,
        proto: &JsObject,
        ctx: &mut Context,
        (ports, moved, modules): (&[JsObject], &[JsObject], bool),
        available: usize,
    ) -> JsResult<Self> {
        let limit = available.min(MAX_DATA_BYTES);
        let mut writer = Writer {
            ports,
            moved,
            proto,
            left: limit,
            ids: HashMap::new(),
            todo: vec![],
            depth: 0,
            items: 0,
            modules,
        };
        let root = writer.value(value)?;
        let mut nodes = Vec::new();
        while let Some((obj, depth)) = writer.todo.get(nodes.len()).cloned() {
            writer.depth = depth;
            nodes.push(writer.node(&obj, ctx)?);
        }
        Ok(Self(Arc::new(Graph {
            root,
            nodes,
            charge: limit - writer.left,
        })))
    }
    pub(in crate::dom) fn charge(&self) -> usize {
        self.0.charge
    }
    /// Whether a module is in it, which only scripts of the same origin can have.
    pub(in crate::dom) fn holds_module(&self) -> bool {
        self.0.nodes.iter().any(|n| n.module.is_some())
    }
    /// What another origin gets of a copy it cannot have: reading it fails.
    pub(in crate::dom) fn unreadable() -> Self {
        Self(Arc::new(Graph {
            charge: 0,
            root: Value::Ref(0),
            nodes: vec![Node {
                kind: "Nothing".into(),
                ..Default::default()
            }],
        }))
    }
    /// Whether `self` and `other` are the same copy.
    pub(in crate::dom) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(in crate::dom) fn read(&self, ctx: &mut Context) -> JsResult<JsValue> {
        self.read_with_ports(ctx, &[])
    }
    pub(in crate::dom) fn read_with_ports(
        &self,
        ctx: &mut Context,
        ports: &[JsObject],
    ) -> JsResult<JsValue> {
        let mut objects = Vec::with_capacity(self.0.nodes.len());
        for node in &self.0.nodes {
            let o = if let Some(bytes) = &node.bytes {
                let b = JsArrayBuffer::from_bytes(bytes, ctx)?;
                JsObject::from(b)
            } else if let Some(module) = &node.module {
                wasm::handle(module.clone())
            } else if let Some(key) = &node.key {
                subtle::handle(key.clone(), ctx)?
            } else if let Some(pixels) = &node.bitmap {
                bitmap::handle(pixels.clone(), ctx).ok_or_else(illegal)?
            } else if let Some(len) = node.length {
                let array = JsArray::new(ctx)?;
                array.set(js_string!("length"), len, true, ctx)?;
                JsObject::from(array)
            } else {
                JsObject::with_object_proto(ctx.intrinsics())
            };
            objects.push(o);
        }
        let decode = |v: &Value, objects: &[JsObject]| -> JsValue {
            match v {
                Value::Null => JsValue::null(),
                Value::Undefined => JsValue::undefined(),
                Value::Bool(b) => (*b).into(),
                Value::Number(n) => (*n).into(),
                Value::BigInt(n) => JsBigInt::from_string_radix(n, 16)
                    .expect("stored hexadecimal integer")
                    .into(),
                Value::Text(s) => JsString::from(s.as_slice()).into(),
                Value::Ref(idx) => objects[*idx].clone().into(),
                Value::Port(idx) => ports
                    .get(*idx)
                    .cloned()
                    .map(JsValue::from)
                    .unwrap_or_default(),
            }
        };
        // Buffers and arrays exist before views. Populate containers and
        // error causes only after every identity is available, including cycles.
        for mode in [1, 2] {
            for (i, node) in self.0.nodes.iter().enumerate() {
                if node.kind.is_empty()
                    || (mode == 2 && !matches!(node.kind.as_str(), "Map" | "Set" | "Error"))
                {
                    continue;
                }
                let values =
                    JsArray::from_iter(node.fields.iter().map(|v| decode(v, &objects)), ctx);
                let out = codec(
                    ctx,
                    [
                        mode.into(),
                        objects[i].clone().into(),
                        JsString::from(node.kind.as_str()).into(),
                        values.into(),
                    ],
                )?;
                if mode == 1 {
                    objects[i] = out.as_object().ok_or_else(illegal)?;
                }
            }
        }
        for (o, node) in objects.iter().zip(&self.0.nodes) {
            for (key, value) in &node.properties {
                o.create_data_property_or_throw(
                    JsString::from(key.as_slice()),
                    decode(value, &objects),
                    ctx,
                )?;
            }
        }
        Ok(decode(&self.0.root, &objects))
    }
}

// IndexedDB keys, between a copy and the form that the database orders.
impl HistoryState {
    /// The key that a copy of a validated key holds.
    pub(in crate::dom) fn to_key(&self) -> Option<Key> {
        fn key(g: &Graph, v: &Value, depth: usize) -> Option<Key> {
            Some(match v {
                Value::Number(n) => Key::Number(*n),
                Value::Text(s) => Key::Text(s.clone()),
                Value::Ref(index) if depth < 16 => {
                    let n = g.nodes.get(*index)?;
                    if let Some(bytes) = &n.bytes {
                        Key::Binary(bytes.clone())
                    } else if n.length.is_some() {
                        let items = n.properties.iter();
                        let items = items.map(|(_, v)| key(g, v, depth + 1));
                        Key::Array(items.collect::<Option<_>>()?)
                    } else {
                        match (n.kind.as_str(), n.fields.first()) {
                            ("Date", Some(Value::Number(time))) => Key::Date(*time),
                            _ => return None,
                        }
                    }
                }
                _ => return None,
            })
        }
        key(&self.0, &self.0.root, 0)
    }

    /// A copy that reads as `key`.
    pub(in crate::dom) fn from_key(key: Key) -> Self {
        fn value(key: Key, nodes: &mut Vec<Node>) -> Value {
            let mut node = Node::default();
            match key {
                Key::Number(n) => return Value::Number(n),
                Key::Text(s) => return Value::Text(s),
                Key::Date(time) => {
                    node.kind = "Date".into();
                    node.fields = vec![Value::Number(time)];
                }
                Key::Binary(bytes) => node.bytes = Some(bytes),
                Key::Array(items) => {
                    node.length = Some(items.len() as u32);
                    for (i, item) in items.into_iter().enumerate() {
                        let name = i.to_string().encode_utf16().collect();
                        node.properties.push((name, value(item, nodes)));
                    }
                }
            }
            nodes.push(node);
            Value::Ref(nodes.len() - 1)
        }
        let mut nodes = Vec::new();
        let root = value(key, &mut nodes);
        Self(Arc::new(Graph {
            root,
            nodes,
            charge: 0,
        }))
    }
}

// Between processes a copy is the JSON text of its graph: `{"root": value, "nodes": [node…]}`.
// `null`, booleans, finite numbers and strings are themselves, other values are arrays with a
// tag. The text comes from another renderer, so `from_remote` takes only graphs that a page could
// have made: indices within the nodes and the ports that came along, and for each kind the fields
// that the codec writes. A blob is its bytes and its type, not an entry of the sender's store.
impl HistoryState {
    /// The longest text of one copy, in bytes.
    pub(in crate::dom) const MAX_REMOTE: usize = 1 << 20;

    pub(in crate::dom) fn to_remote(&self) -> Option<String> {
        use serde_json::{Value as Json, json};
        fn encode(v: &Value) -> Option<Json> {
            Some(match v {
                Value::Null => Json::Null,
                Value::Bool(b) => Json::Bool(*b),
                Value::Number(n) => match serde_json::Number::from_f64(*n) {
                    Some(n) => Json::Number(n),
                    None => json!(["number", n.to_string()]),
                },
                Value::Text(s) => match String::from_utf16(s) {
                    Ok(s) => Json::String(s),
                    // A lone surrogate is no text in JSON.
                    Err(_) => json!(["units", s]),
                },
                Value::Undefined => json!(["undefined"]),
                Value::BigInt(digits) => json!(["bigint", digits]),
                Value::Ref(index) => json!(["ref", index]),
                Value::Port(index) => json!(["port", index]),
            })
        }
        if self.0.charge > Self::MAX_REMOTE {
            return None;
        }
        let nodes = self.0.nodes.iter().map(|n| {
            if let Some(bytes) = &n.bytes {
                return Some(json!({"bytes": BASE64.encode(bytes)}));
            }
            // A module stays in its agent cluster, the material of a key and pixels in their process.
            if n.module.is_some() || n.key.is_some() || n.bitmap.is_some() {
                return None;
            }
            let mut node = serde_json::Map::new();
            if !n.kind.is_empty() {
                let fields = n.fields.iter().map(encode).collect::<Option<Vec<_>>>()?;
                node.insert("kind".into(), Json::String(n.kind.clone()));
                node.insert("fields".into(), Json::Array(fields));
            }
            if let Some(length) = n.length {
                node.insert("length".into(), length.into());
            }
            let properties = n.properties.iter().map(|(key, value)| {
                Some(Json::Array(vec![
                    encode(&Value::Text(key.clone()))?,
                    encode(value)?,
                ]))
            });
            let properties = properties.collect::<Option<Vec<_>>>()?;
            if !properties.is_empty() {
                node.insert("properties".into(), Json::Array(properties));
            }
            Some(Json::Object(node))
        });
        let nodes = nodes.collect::<Option<Vec<_>>>()?;
        let graph = json!({"root": encode(&self.0.root)?, "nodes": nodes});
        let text = serde_json::to_string(&graph).ok()?;
        (text.len() <= Self::MAX_REMOTE).then_some(text)
    }

    /// The copy that `s` holds, of a message that transfers `ports` ports.
    pub(in crate::dom) fn from_remote(s: &str, ports: usize) -> Option<Self> {
        use serde_json::Value as Json;
        fn decode(v: Json, (count, ports): (usize, usize)) -> Option<Value> {
            Some(match v {
                Json::Null => Value::Null,
                Json::Bool(b) => Value::Bool(b),
                Json::Number(n) => Value::Number(n.as_f64()?),
                Json::String(s) => Value::Text(s.encode_utf16().collect()),
                Json::Object(_) => return None,
                Json::Array(tagged) => {
                    let mut parts = tagged.into_iter();
                    let tag = parts.next()?;
                    let given = parts.next();
                    if parts.next().is_some() {
                        return None;
                    }
                    match (tag.as_str()?, given) {
                        ("undefined", None) => Value::Undefined,
                        ("number", Some(Json::String(s))) => Value::Number(match s.as_str() {
                            "NaN" => f64::NAN,
                            "inf" => f64::INFINITY,
                            "-inf" => f64::NEG_INFINITY,
                            _ => return None,
                        }),
                        ("bigint", Some(Json::String(s))) => {
                            let digits = s.strip_prefix('-').unwrap_or(&s);
                            let good = !digits.is_empty()
                                && digits.len() <= 1 << 14
                                && digits.bytes().all(|b| b.is_ascii_hexdigit());
                            Value::BigInt(good.then_some(s)?)
                        }
                        ("units", Some(units)) => Value::Text(serde_json::from_value(units).ok()?),
                        ("ref", Some(index)) => {
                            let index = usize::try_from(index.as_u64()?).ok()?;
                            Value::Ref(Some(index).filter(|i| *i < count)?)
                        }
                        ("port", Some(index)) => {
                            let index = usize::try_from(index.as_u64()?).ok()?;
                            Value::Port(Some(index).filter(|i| *i < ports)?)
                        }
                        _ => return None,
                    }
                }
            })
        }
        let list = |v: Option<Json>| match v {
            None => Some(vec![]),
            Some(Json::Array(list)) => Some(list),
            Some(_) => None,
        };
        if s.len() > Self::MAX_REMOTE {
            return None;
        }
        let Json::Object(mut graph) = serde_json::from_str(s).ok()? else {
            return None;
        };
        let given = list(graph.remove("nodes"))?;
        let count = (given.len(), ports);
        let root = decode(graph.remove("root")?, count)?;
        // Holes of arrays cost the sender what elements do, and no less here.
        let mut slots = MAX_ITEMS;
        let mut nodes = Vec::with_capacity(given.len());
        for node in given {
            let Json::Object(mut node) = node else {
                return None;
            };
            let mut out = Node::default();
            if let Some(bytes) = node.remove("bytes") {
                out.bytes = Some(BASE64.decode(bytes.as_str()?).ok()?);
                nodes.push(out);
                continue;
            }
            if let Some(kind) = node.remove("kind") {
                out.kind = kind.as_str()?.to_owned();
            }
            for field in list(node.remove("fields"))? {
                out.fields.push(decode(field, count)?);
            }
            if let Some(length) = node.remove("length") {
                let length = u32::try_from(length.as_u64()?).ok()?;
                slots = slots.checked_sub(length as usize)?;
                out.length = Some(length);
            }
            for pair in list(node.remove("properties"))? {
                let [key, value]: [Json; 2] = list(Some(pair))?.try_into().ok()?;
                let Value::Text(key) = decode(key, count)? else {
                    return None;
                };
                out.properties.push((key, decode(value, count)?));
            }
            nodes.push(out);
        }
        nodes.iter().all(|n| n.made_by_codec(&nodes)).then(|| {
            Self(Arc::new(Graph {
                root,
                nodes,
                charge: s.len() * 2,
            }))
        })
    }
}

impl Node {
    /// Whether the kind and the fields are such as the codec (`clone.js`) writes.
    fn made_by_codec(&self, nodes: &[Node]) -> bool {
        let buffer = |v: &Value| match v {
            Value::Ref(i) => nodes[*i].bytes.is_some(),
            _ => false,
        };
        let text = |v: &Value| matches!(v, Value::Text(_));
        let optional = |v: &Value| matches!(v, Value::Text(_) | Value::Undefined);
        let count =
            |v: &Value| matches!(v, Value::Number(n) if (0. ..=MAX_DATA_BYTES as f64).contains(n));
        let plain = self.length.is_none() && self.properties.is_empty();
        match (self.kind.as_str(), self.fields.as_slice()) {
            ("", fields) => fields.is_empty(),
            _ if !plain => false,
            ("Map", fields) => fields.len().is_multiple_of(2),
            ("Set", _) | ("Date", [Value::Number(_)]) => true,
            ("RegExp", [source, flags]) => text(source) && text(flags),
            ("Box", [v]) => !matches!(
                v,
                Value::Ref(_) | Value::Port(_) | Value::Undefined | Value::Null
            ),
            ("Exception", [message, name]) => text(message) && text(name),
            ("View", [kind, data, offset, length]) => {
                count(kind) && buffer(data) && count(offset) && count(length)
            }
            ("Blob", [data, kind]) => buffer(data) && text(kind),
            ("File", [data, kind, name, Value::Number(_)]) => {
                buffer(data) && text(kind) && text(name)
            }
            ("ImageData", [data, numbers @ ..]) => {
                numbers.len() == 4 && buffer(data) && numbers.iter().all(count)
            }
            ("Error", [Value::Number(kind), message, Value::Bool(_), _, _, stack]) => {
                (0. ..8.).contains(kind) && optional(message) && optional(stack)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_copy_holds_only_what_a_page_could_have_made() {
        for good in [
            r#"{"root":1}"#,
            r#"{"root":["undefined"],"nodes":[]}"#,
            r#"{"root":["ref",0],"nodes":[{"properties":[["self",["ref",0]]]}]}"#,
            r#"{"root":["ref",0],"nodes":[{"length":3}]}"#,
            r#"{"root":["ref",1],"nodes":[{"bytes":"AAAA"},{"kind":"View","fields":[0,["ref",0],0,3]}]}"#,
            r#"{"root":["bigint","-ff"]}"#,
            r#"{"root":["ref",1],"nodes":[{"bytes":"AAAA"},{"kind":"Blob","fields":[["ref",0],"text/html"]}]}"#,
            r#"{"root":["ref",1],"nodes":[{"bytes":"AAAA"},{"kind":"File","fields":[["ref",0],"","a.txt",5]}]}"#,
        ] {
            let copy = HistoryState::from_remote(good, 0).expect(good);
            let text = copy.to_remote().expect(good);
            assert!(HistoryState::from_remote(&text, 0).is_some(), "{good}");
        }
        let port = r#"{"root":["port",1]}"#;
        let copy = HistoryState::from_remote(port, 2).unwrap();
        assert!(HistoryState::from_remote(&copy.to_remote().unwrap(), 2).is_some());
        assert!(HistoryState::from_remote(port, 1).is_none());
        for bad in [
            "",
            "1",
            r#"{"root":["ref",0]}"#,
            r#"{"root":["port",1],"nodes":[{}]}"#,
            r#"{"root":1,"nodes":[{"kind":"Box","fields":[["port",0]]}]}"#,
            r#"{"root":["bigint","xyz"]}"#,
            r#"{"root":["bigint","-"]}"#,
            r#"{"root":["number","1"]}"#,
            r#"{"root":["undefined",1]}"#,
            r#"{"root":1,"nodes":[{"length":4294967295}]}"#,
            r#"{"root":1,"nodes":[{"length":200000},{"length":200000}]}"#,
            r#"{"root":1,"nodes":[{"kind":"View","fields":[0,1000000000,0,0]}]}"#,
            r#"{"root":1,"nodes":[{"kind":"View","fields":[0,["ref",0],0,0]}]}"#,
            r#"{"root":1,"nodes":[{"kind":"Blob","fields":[1,"text/html"]}]}"#,
            r#"{"root":1,"nodes":[{"kind":"File","fields":[["ref",0],"","a",1]}]}"#,
            r#"{"root":1,"nodes":[{"bytes":""},{"kind":"File","fields":[["ref",0],"",1,1]}]}"#,
            r#"{"root":1,"nodes":[{"kind":"Map","fields":[1]}]}"#,
            r#"{"root":1,"nodes":[{"kind":"Date","fields":["1"]}]}"#,
            r#"{"root":1,"nodes":[{"kind":"Error","fields":[8,"a",false,1,1,"b"]}]}"#,
            r#"{"root":1,"nodes":[{"kind":"Date","fields":[1],"length":1}]}"#,
        ] {
            assert!(HistoryState::from_remote(bad, 1).is_none(), "{bad}");
        }
        let long = format!(r#"{{"root":"{}"}}"#, "a".repeat(HistoryState::MAX_REMOTE));
        assert!(HistoryState::from_remote(&long, 0).is_none());
    }
}
